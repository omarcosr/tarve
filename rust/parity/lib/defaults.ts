// What native assumes for a node key a document leaves out, read from native's own decoder so the
// comparator cannot drift from it: native/src/protocol/wire.rs maps each JSON key to a `Node` or
// `NodeExtra` field (`node_props!`), and native/src/protocol.rs gives the field's type (`Node`),
// its default (`NO_EXTRA`, `Node::blank`) or its enum's default (`name_enum! … default X = "x"`).
// A key holding that value means the same as no key.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ROOT } from "./project";

let cached: Map<string, unknown> | undefined;

function body(text: string, start: string): string {
  const at = text.indexOf(start);
  if (at < 0) throw new Error(`native defaults: \`${start}\` not found`);
  let depth = 0;
  for (let i = text.indexOf("{", at); i < text.length; i++) {
    if (text[i] === "{") depth++;
    else if (text[i] === "}" && --depth === 0) return text.slice(text.indexOf("{", at) + 1, i);
  }
  throw new Error(`native defaults: \`${start}\` is not closed`);
}

const structCached = new Map<string, Map<string, unknown>>();

/**
 * What native assumes for a key a structured node value leaves out: `control` (`pub struct
 * Control`), `aria` (`Aria`) and its virtual `nodes` (`AccessibleNode`, flattening `Aria`),
 * `highlight` (`TextHighlight`), `textClient` (`TextClient`), read from their serde defaults (a
 * field's `#[serde(default)]` or `default = "fn"`, or the struct's).
 */
export function nativeValueDefaults(key: string): Map<string, unknown> | undefined {
  const structs = ({ control: ["Control"], aria: ["Aria"], nodes: ["AccessibleNode", "Aria"], highlight: ["TextHighlight"], textClient: ["TextClient"] } as Record<string, string[]>)[key];
  if (!structs) return undefined;
  const cached = structCached.get(key);
  if (cached) return cached;
  const protocol = ["protocol.rs", "protocol/text_client.rs"]
    .map(file => readFileSync(join(ROOT, "native/src", file), "utf8").replaceAll("\r\n", "\n"))
    .join("\n");
  const camel = (name: string) => name.replace(/_(\w)/g, (_, c: string) => c.toUpperCase());
  const out = new Map<string, unknown>();
  for (const name of structs) {
    const at = protocol.indexOf(`pub struct ${name} {`);
    const whole = /#\[serde\([^\]]*\bdefault\b[^\]]*\)\]\s*$/.test(protocol.slice(Math.max(0, at - 120), at));
    for (const match of body(protocol, `pub struct ${name} {`).matchAll(/(#\[serde\(default(?: = "(\w+)")?\)\]\s*)?pub (\w+): ([^,\n]+),/g)) {
      const [, attr, fn, field, type] = match as unknown as [string, string | undefined, string | undefined, string, string];
      if (fn) {
        const value = new RegExp(`fn ${fn}\\(\\) -> \\w+ \\{\\s*(-?[\\d.]+)\\s*\\}`).exec(protocol)?.[1];
        if (value !== undefined) out.set(camel(field), Number(value));
      } else if (!attr && !whole) continue;
      else if (type === "bool") out.set(camel(field), false);
      else if (/^f(32|64)$/.test(type)) out.set(camel(field), 0);
    }
  }
  if (key === "control" && !out.has("max")) throw new Error("native defaults: Control's `max` default not read from protocol.rs");
  structCached.set(key, out);
  return out;
}

let aliases: Map<string, Map<string, string>> | undefined;

/**
 * The other names native reads a node key's value by, each to the one it writes: a variant's
 * `#[serde(alias = "off")]` in an enum a node field holds (`autoCapitalize: "off"` is `"none"`).
 */
export function nativeAliases(): Map<string, Map<string, string>> {
  if (aliases) return aliases;
  const protocol = ["protocol.rs", "protocol/text_hints.rs"]
    .map(file => readFileSync(join(ROOT, "native/src", file), "utf8").replaceAll("\r\n", "\n"))
    .join("\n");
  const cased = (rename: string, variant: string) => rename === "lowercase" ? variant.toLowerCase() : rename === "camelCase" ? variant[0]!.toLowerCase() + variant.slice(1) : variant;
  const enums = new Map<string, Map<string, string>>();
  for (const [, rename, name, variants] of protocol.matchAll(/#\[serde\(rename_all = "(\w+)"\)\]\s*pub enum (\w+) \{([^}]*)\}/g) as Iterable<[string, string, string, string]>) {
    const names = new Map<string, string>();
    for (const [, alias, variant] of variants.matchAll(/#\[serde\(alias = "([^"]+)"\)\]\s*(\w+)/g) as Iterable<[string, string, string]>) names.set(alias, cased(rename, variant));
    if (names.size) enums.set(name, names);
  }
  const camel = (name: string) => name.replace(/_(\w)/g, (_, c: string) => c.toUpperCase());
  const out = new Map<string, Map<string, string>>();
  for (const [, field, type] of protocol.matchAll(/pub (\w+): Option<(?:\w+::)*(\w+)>/g) as Iterable<[string, string, string]>) {
    const names = enums.get(type);
    if (names) out.set(camel(field), names);
  }
  return aliases = out;
}

export function nativeNodeDefaults(): Map<string, unknown> {
  if (cached) return cached;
  const wire = readFileSync(join(ROOT, "native/src/protocol/wire.rs"), "utf8").replaceAll("\r\n", "\n");
  const protocol = readFileSync(join(ROOT, "native/src/protocol.rs"), "utf8").replaceAll("\r\n", "\n");
  const fieldTypes = new Map<string, string>();
  for (const match of body(protocol, "pub struct Node {").matchAll(/pub (\w+): ([^,\n]+),/g)) fieldTypes.set(match[1]!, match[2]!.trim());
  // `Node::blank` holds each field at the default its JSON gets when absent (`focusable: true`).
  const blankFlags = new Map<string, boolean>();
  for (const match of body(protocol, "pub fn blank(").matchAll(/^\s*(\w+): (true|false),\s*$/gm)) blankFlags.set(match[1]!, match[2] === "true");
  const extraDefaults = new Map<string, string>();
  for (const match of body(protocol, "static NO_EXTRA: NodeExtra = NodeExtra").matchAll(/^\s*(\w+): (.+),\s*$/gm)) extraDefaults.set(match[1]!, match[2]!.trim());
  const enumDefaults = new Map<string, string>();
  for (const match of protocol.matchAll(/name_enum!\s*\{[^{]*?(\w+)\s*\{[^}]*\}\s*default \w+ = "([^"]+)"/g)) enumDefaults.set(match[1]!, match[2]!);
  const out = new Map<string, unknown>();
  for (const match of body(wire, "node_props! {\n").matchAll(/"(\w+)" => (\w+) (\w+)/g)) {
    const [, key, place, field] = match as unknown as [string, string, string, string];
    if (place === "node") {
      const type = fieldTypes.get(field);
      if (type === "bool") out.set(key, blankFlags.get(field) ?? false);
      else if (type && /^[ui](8|16|32|64|size)$|^f(32|64)$/.test(type)) out.set(key, 0);
      else if (type === "String") out.set(key, "");
    } else if (place === "extra") {
      const value = extraDefaults.get(field);
      if (value === "false" || value === "true") out.set(key, value === "true");
      else if (value === "String::new()") out.set(key, "");
      else if (value === "Vec::new()") out.set(key, []);
      else if (value !== undefined && /^-?\d+(\.\d+)?$/.test(value)) out.set(key, Number(value));
    } else if (place === "named") {
      const type = fieldTypes.get(field.replace(/^set_/, ""));
      const value = type && enumDefaults.get(type);
      if (value !== undefined) out.set(key, value);
    }
  }
  if (out.size < 20) throw new Error(`native defaults: only ${out.size} keys read from wire.rs; has its node_props! table changed?`);
  return cached = out;
}
