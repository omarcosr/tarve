// The reactive check's values: a prop's attribute value (as the sweep writes it, in either language)
// read into a small tree, changed into a second value of the same shape, and written as the Rust
// that binds the prop to a phase signal. Only literals, object literals and arrays are read; any
// other expression (a call, markup, a closure) stays text.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { STYLE_KEY_KINDS } from "../../../packages/protocol/src/generated/style-keys";
import { ROOT } from "./project";

export type Val =
  | { k: "str"; text: string }
  | { k: "num"; text: string }
  | { k: "bool"; text: string }
  | { k: "obj"; members: { name: string; quoted: boolean; value: Val }[] }
  | { k: "arr"; items: Val[] }
  | { k: "raw"; text: string };

/** The value of an attribute as written: `name="x"` → `"x"`, `name={x}` → `x`. */
export function attributeValue(attribute: string): string {
  const at = attribute.indexOf("=");
  if (at < 0) return "true";
  const value = attribute.slice(at + 1).trim();
  return value.startsWith("{") && value.endsWith("}") ? value.slice(1, -1).trim() : value;
}

class Reader {
  at = 0;
  constructor(readonly text: string) {}
  space(): void { while (/\s/.test(this.text[this.at] ?? "")) this.at++; }
  peek(): string { this.space(); return this.text[this.at] ?? ""; }
  fail(why: string): never { throw new Error(`${why} at ${this.at} in ${this.text}`); }
  expect(char: string): void { if (this.peek() !== char) this.fail(`expected ${char}`); this.at++; }

  string(): string {
    const quote = this.text[this.at]!, start = this.at++;
    while (this.at < this.text.length && this.text[this.at] !== quote) this.at += this.text[this.at] === "\\" ? 2 : 1;
    if (this.at >= this.text.length) this.fail("an unterminated string");
    return this.text.slice(start, ++this.at);
  }

  /** Text up to the next `,` `}` `]` outside brackets and strings. */
  raw(): string {
    const start = this.at;
    let depth = 0;
    while (this.at < this.text.length) {
      const c = this.text[this.at]!;
      if (c === '"' || c === "'" || c === "`") { this.string(); continue; }
      if ("([{".includes(c)) depth++;
      else if (")]}".includes(c)) { if (depth === 0) break; depth--; }
      else if (c === "," && depth === 0) break;
      this.at++;
    }
    return this.text.slice(start, this.at).trim();
  }

  value(): Val {
    const c = this.peek();
    const start = this.at;
    if (c === "{") {
      this.at++;
      const members: { name: string; quoted: boolean; value: Val }[] = [];
      while (this.peek() !== "}") {
        let name: string, quoted = false;
        if (this.peek() === '"') { name = JSON.parse(this.string()); quoted = true; }
        else {
          const match = /^[A-Za-z_$][\w$]*/.exec(this.text.slice(this.at));
          if (!match) return this.rawFrom(start);
          name = match[0]; this.at += name.length;
        }
        if (this.peek() !== ":") return this.rawFrom(start);
        this.at++;
        members.push({ name, quoted, value: this.value() });
        if (this.peek() === ",") this.at++;
        else if (this.peek() !== "}") return this.rawFrom(start);
      }
      this.at++;
      return this.end(start, { k: "obj", members });
    }
    if (c === "[") {
      this.at++;
      const items: Val[] = [];
      while (this.peek() !== "]") {
        items.push(this.value());
        if (this.peek() === ",") this.at++;
        else if (this.peek() !== "]") return this.rawFrom(start);
      }
      this.at++;
      return this.end(start, { k: "arr", items });
    }
    if (c === '"') return this.end(start, { k: "str", text: this.string() });
    const literal = /^(-?\d+(\.\d+)?)|^(true|false)\b/.exec(this.text.slice(this.at));
    if (literal) {
      this.at += literal[0].length;
      return this.end(start, literal[1] !== undefined ? { k: "num", text: literal[0] } : { k: "bool", text: literal[0] });
    }
    return { k: "raw", text: this.raw() };
  }

  /** A value read whole: what follows it must end it, else all of it is text. */
  private end(start: number, value: Val): Val {
    const next = this.peek();
    return next === "" || next === "," || next === "}" || next === "]" ? value : this.rawFrom(start);
  }

  private rawFrom(start: number): Val {
    this.at = start;
    return { k: "raw", text: this.raw() };
  }
}

export function parseValue(text: string): Val {
  const reader = new Reader(text);
  const value = reader.value();
  if (reader.peek() !== "") return { k: "raw", text: text.trim() };
  return value;
}

export function printValue(value: Val): string {
  switch (value.k) {
    case "obj": return value.members.length ? `{ ${value.members.map(m => `${m.quoted ? JSON.stringify(m.name) : m.name}: ${printValue(m.value)}`).join(", ")} }` : "{}";
    case "arr": return `[${value.items.map(printValue).join(", ")}]`;
    default: return value.text;
  }
}

export const hasObject = (value: Val): boolean => value.k === "obj" || (value.k === "arr" && value.items.some(hasObject));
export const isMarkup = (value: Val): boolean => value.k === "raw" && value.text.startsWith("<");

/** A string literal's text changed: a colour to another colour, a date to the next day, else `-b` added. */
function changedString(text: string): string {
  const inner = text.slice(1, -1);
  if (/^#[0-9a-fA-F]{3,8}$/.test(inner)) return `"${inner.toLowerCase() === "#0000ff" ? "#00ff00" : "#0000ff"}"`;
  if (/^\d{4}-\d{2}-\d{2}$/.test(inner)) {
    const day = new Date(`${inner}T00:00:00Z`);
    day.setUTCDate(day.getUTCDate() + 1);
    return `"${day.toISOString().slice(0, 10)}"`;
  }
  return `"${inner}-b"`;
}

/**
 * A second value of the same shape: its first number one more, else its last string changed
 * (labels follow the ids and values others refer to), else its first boolean the other one; markup
 * gets its first text changed. `undefined` when it holds none of those.
 */
export function mutate(value: Val, language: "ts" | "rust"): Val | undefined {
  const order: Val["k"][] = ["num", "str", "bool"];
  for (const kind of order) {
    const leaves: Val[] = [];
    const find = (v: Val): void => {
      if (v.k === "obj") v.members.forEach(m => find(m.value));
      else if (v.k === "arr") v.items.forEach(find);
      else if (v.k === kind) leaves.push(v);
    };
    find(value);
    const target = kind === "str" ? leaves.at(-1) : leaves[0];
    if (!target) continue;
    const walk = (v: Val): Val => {
      if (v.k === "obj") return { ...v, members: v.members.map(m => ({ ...m, value: walk(m.value) })) };
      if (v.k === "arr") return { ...v, items: v.items.map(walk) };
      if (v !== target) return v;
      if (v.k === "num") return { k: "num", text: v.text.includes(".") ? String(Number(v.text) + 1) : String(BigInt(v.text) + 1n) };
      if (v.k === "bool") return { k: "bool", text: v.text === "true" ? "false" : "true" };
      return { k: "str", text: changedString(v.text) };
    };
    return walk(value);
  }
  if (value.k !== "raw") return undefined;
  const text = value.text;
  if (isMarkup(value)) {
    const match = language === "rust" ? /"((?:[^"\\]|\\.)*)"/.exec(text) : />([^<>{}]*[^<>{}\s][^<>{}]*)</.exec(text);
    if (!match) return undefined;
    const replaced = language === "rust" ? `"${match[1]}-b"` : `>${match[1]}-b<`;
    return { k: "raw", text: text.slice(0, match.index) + replaced + text.slice(match.index + match[0].length) };
  }
  const number = /(?<![\w.])(-?\d+(\.\d+)?)(?![\w.])/.exec(text);
  if (!number) return undefined;
  const next = number[2] ? String(Number(number[1]) + 1) : String(BigInt(number[1]!) + 1n);
  return { k: "raw", text: text.slice(0, number.index) + next + text.slice(number.index + number[0].length) };
}

const KEYWORDS = new Set(["as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where", "while", "abstract", "become", "box", "do", "final", "macro", "override", "priv", "typeof", "unsized", "virtual", "yield", "try", "gen"]);

/** A member's setter as `view!` names it: a quoted name camel-cased, a keyword raw. */
function memberIdent(name: string, quoted: boolean): string {
  const ident = quoted ? name.replace(/[-_\s]+([A-Za-z0-9])/g, (_, c: string) => c.toUpperCase()) : name;
  if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(ident)) throw new Error(`member ${JSON.stringify(name)} has no Rust name`);
  return KEYWORDS.has(ident) ? `r#${ident}` : ident;
}

const key = (name: string) => `{ ::tarve::__private::key(${JSON.stringify(name)}) }`;

/** The setter calls an object literal is in `view!` (tarve-macros object.rs): `o.a(1).__object::<..>(|o| ..)`. */
function chain(receiver: string, members: { name: string; quoted: boolean; value: Val }[]): string {
  let out = receiver;
  for (const member of members) {
    const ident = memberIdent(member.name, member.quoted);
    const plainName = ident.replace(/^r#/, "");
    if (member.value.k === "obj") out += `.__object::<${key(plainName)}, _>(${objectClosure(member.value)})`;
    else if (member.value.k === "arr" && member.value.items.some(hasObject)) out += `.__list::<${key(plainName)}, _>(${listClosure(member.value)})`;
    else out += `.${ident}(${printValue(member.value)})`;
  }
  return out;
}

/** `|o| o.label("x")`: an object literal as the closure over its options value. */
export function objectClosure(value: Val): string {
  if (value.k !== "obj") throw new Error(`not an object literal: ${printValue(value)}`);
  return `|o| ${chain("o", value.members)}`;
}

/** `|l| l.item(|o| ..).value(x)`: an array holding object literals as the closure over its list. */
export function listClosure(value: Val): string {
  if (value.k !== "arr") throw new Error(`not an array: ${printValue(value)}`);
  return `|l| l${value.items.map(item => item.k === "obj" ? `.item(${objectClosure(item)})` : `.value(${printValue(item)})`).join("")}`;
}

/** `|m| m.__entry("time", 1).__entry_object("k", |o| ..)`: a map's object literal (tarve-macros object.rs `map_chain`), its keys data. */
export function mapClosure(value: Val): string {
  if (value.k !== "obj") throw new Error(`not an object literal: ${printValue(value)}`);
  return `|m| m${value.members.map(m => {
    const name = JSON.stringify(m.name);
    if (m.value.k === "obj") return `.__entry_object(${name}, ${objectClosure(m.value)})`;
    if (m.value.k === "arr" && m.value.items.some(hasObject)) return `.__entry_list(${name}, ${listClosure(m.value)})`;
    return `.__entry(${name}, ${printValue(m.value)})`;
  }).join("")}`;
}

/**
 * How a value binds in Rust, as `view!` would take the value written in place: a style object on
 * `style` (compiled by the macro), an object literal on a map prop (its keys data), an object
 * literal or an array holding some (a prop's options value, `Member`), markup (a view), else an
 * expression the prop's setter converts.
 */
export type ValueClass = "scalar" | "style" | "object" | "map" | "list" | "markup";
/**
 * The inventory types of the props whose value is written as `style`'s is (`contentStyle`,
 * `triggerStyle`…: tarve-macros view.rs `STYLE_PROPS`, which its test checks against the same types).
 */
export const STYLE_TYPES = new Set(["Style", "StyleInput", "Reactive<Style>", "Reactive<StyleInput>"]);
/** `mapTyped`: a prop `view!` writes as a map (tarve-macros object.rs `MAP_PROPS`). */
export function classOf(prop: string, value: Val, styleTyped = prop === "style", mapTyped = false): ValueClass {
  if (isMarkup(value)) return "markup";
  if (mapTyped && value.k === "obj") return "map";
  if (styleTyped && value.k === "obj") return "style";
  if (value.k === "obj") return "object";
  if (value.k === "arr" && value.items.some(hasObject)) return "list";
  return "scalar";
}

/**
 * The Rust attribute value binding `prop` to the phase signal `__phase`: A, then B, or (with no B)
 * absent then A. `tag` is the Rust path of the element or component (object literals are typed by
 * its props).
 */
export function rustBinding(prop: string, cls: ValueClass, a: Val, b: Val | undefined, tag: string): string {
  const value = (v: Val) => rustValue(prop, cls, v, tag);
  if (!b) return cls === "markup" ? `absent_view(__phase, move || ${value(a)})` : `absent(__phase, ${value(a)})`;
  // Markup is a view, class text any string: the closure returns them as written.
  if (cls === "markup" || prop === "class" || prop === "className") return `move || if __phase.get() == 0 { ${value(a)} } else { ${value(b)} }`;
  return `bind(__phase, ${value(a)}, ${value(b)})`;
}

/** One value as Rust writes it in place, as `view!` would take the value written there. */
export function rustValue(prop: string, cls: ValueClass, value: Val, tag: string): string {
  // Function calls, not macros: `view!` lowers the markup an object literal may hold only outside
  // macro calls.
  const member = key(prop.replace(/[-:]/g, "_"));
  switch (cls) {
    case "style": return styleValue(value);
    case "object": return `object_value::<${member}, _, _>(${tag}, ${objectClosure(value)})`;
    case "map": return `map_value::<${member}, _, _>(${tag}, ${mapClosure(value)})`;
    case "list": return `list_value::<${member}, _, _>(${tag}, ${listClosure(value)})`;
    default: return printValue(value);
  }
}

/** The TSX expression binding a prop to the phase signal `p`. */
export const tsBinding = (a: Val, b: Val | undefined) => b ? `p.value === 0 ? ${printValue(a)} : ${printValue(b)}` : `p.value === 0 ? undefined : ${printValue(a)}`;

/** The TSX expression giving a prop its value in each phase: `[A, A, B][p.value]`. */
export const tsPhases = (values: Val[]) => `[${values.map(printValue).join(", ")}][p.value]`;

/**
 * The Rust attribute value giving a prop `values[phase]` in each phase, for any number of distinct
 * values: each one past the first bound in the phases it holds, `bind_in` around the others.
 */
export function rustPhases(prop: string, cls: ValueClass, values: Val[], tag: string): string {
  const distinct = [...new Map(values.map(v => [printValue(v), v])).values()];
  if (cls === "markup" || prop === "class" || prop === "className") {
    const arms = distinct.slice(1).map(v => `${values.flatMap((w, phase) => printValue(w) === printValue(v) ? [phase] : []).join(" | ")} => ${rustValue(prop, cls, v, tag)},`);
    return `move || match __phase.get() { ${arms.join(" ")} _ => ${rustValue(prop, cls, distinct[0]!, tag)} }`;
  }
  let out = rustValue(prop, cls, distinct[0]!, tag);
  for (const v of distinct.slice(1)) {
    const phases = values.flatMap((w, phase) => printValue(w) === printValue(v) ? [phase] : []);
    out = `bind_in(__phase, &[${phases.join(", ")}], ${out}, ${rustValue(prop, cls, v, tag)})`;
  }
  return out;
}

/** Members whose value names an item (its key, its text): what `vary` changes. */
const NAMING = /^(id|key|value|label|title|name|text|header|description|content|href|src)$/i;

/**
 * Another item of a list like `value`, told apart from it: a string or number item changed
 * `times` times (as `mutate` changes one), an object item's naming members (`id`, `value`,
 * `label`…) changed so; other members (kinds, colours, flags) stay valid as they are.
 */
export function vary(value: Val, times: number): Val {
  const change = (v: Val): Val => {
    if (v.k === "num") return { k: "num", text: v.text.includes(".") ? String(Number(v.text) + times) : String(BigInt(v.text) + BigInt(times)) };
    if (v.k !== "str") return v;
    let text = v.text;
    for (let i = 0; i < times; i++) text = changedString(text);
    return { k: "str", text };
  };
  if (value.k === "obj") return { ...value, members: value.members.map(m => NAMING.test(m.name) ? { ...m, value: change(m.value) } : m) };
  return change(value);
}

/**
 * The CSS names `style!` writes under a key (rust/tarve/src/lib.rs `@alias` rules): `color` is
 * `foreground` through `style_alias::same`.
 */
export const STYLE_ALIASES = new Map([...readFileSync(join(ROOT, "rust", "tarve", "src", "lib.rs"), "utf8").replaceAll("\r\n", "\n")
  .matchAll(/\(@entries \$style:ident (\w+) : \$value:expr[^\n]*\n\s*\$crate::__private::style!\(@alias \$style (\w+) (\w+)/g)].map(m => [m[1]!, { key: m[2]!, map: m[3]! }]));

/** Whether a style key's object value is a nested style (`hover`, `md`), not a value of its own. */
export const nests = (key: string) => ["state", "style"].includes((STYLE_KEY_KINDS as Record<string, string>)[key] ?? "");

/** An object or list inside a style value, as `style_value!` builds one. */
const builtValue = (value: Val): string => value.k === "obj" ? `::tarve::__private::style_value!({ ${value.members.map(m => `${JSON.stringify(m.name)}: ${builtValue(m.value)}`).join(", ")} })`
  : value.k === "arr" ? `::tarve::__private::style_value!([${value.items.map(builtValue).join(", ")}])` : printValue(value);

/** Each member set on a `BoundStyle`: a nested style as one, a CSS name through its alias rule. */
function setters(value: Extract<Val, { k: "obj" }>): string {
  return value.members.map(m => {
    const given = m.value.k === "obj" && nests(m.name) ? `::tarve::BoundStyle::new()${setters(m.value)}` : builtValue(m.value);
    const alias = STYLE_ALIASES.get(m.name);
    return alias ? `.alias(::tarve::StyleKey::${alias.key}, ::tarve::__private::style_alias::${alias.map}, ${given})` : `.set(style_key(${JSON.stringify(m.name)}), ${given})`;
  }).join("");
}

/** A style object as the Rust style it is: `phase_style(|s| s.set(style_key("padding"), 4))`. */
export function styleValue(value: Val): string {
  if (value.k !== "obj") throw new Error(`not a style object: ${printValue(value)}`);
  return `phase_style(|s| s${setters(value)})`;
}
