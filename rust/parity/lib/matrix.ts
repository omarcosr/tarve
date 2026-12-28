// The style and class matrix (rust/parity/generate.ts, under TARVE_PARITY_MATRIX): every key of the
// style schema, every host key markup takes and every CSS name a surface's TSX style type adds, each with one
// valid value, and one class of each Tailwind family tarve_style::classes or tailwind.ts knows.
// Keys and families are read from the sources that define them; only the values of keys whose
// kind does not fix a shape (objects, lists, free strings) are written here, and a new key of such
// a kind without one stops the generator.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { STYLE_ENUMS, STYLE_KEY_KINDS, STYLE_KEYS } from "../../../packages/protocol/src/generated/style-keys";
import { tw } from "../../../packages/core/src/tailwind";
import { LOGICAL_SIDES, SIDES, STATE_VARIANTS, WRAPPER_VARIANTS } from "../../../packages/core/src/tailwind-tables";
import { ROOT } from "./project";

const read = (path: string) => readFileSync(join(ROOT, path), "utf8").replaceAll("\r\n", "\n");

/** What the matrix gives each key of `style` kind (`md`, `odd`…): a nested style. */
export const NESTED_SAMPLE = { background: "#123456" } as const;

/** A value for each kind whose shape the kind fixes (`style-keys.ts` STYLE_KEY_KINDS). */
const BY_KIND: Record<string, string> = {
  number: "3", length: "120", color: `"#ff0000"`, paint: `"#00ff00"`, bool: "true",
  insets: "2", paddings: "6", margins: "5", radius: "6",
  shadow: `{ x: 1, y: 2, blur: 3, color: "#000000" }`, transform: "{ scale: 1.5 }",
  state: `{ background: "#0000ff" }`, style: `{ background: ${JSON.stringify(NESTED_SAMPLE.background)} }`,
};

/** Keys a number other than `BY_KIND`'s suits, keys of shapeless kinds, and the host keys. */
const BY_KEY: Record<string, string> = {
  opacity: "0.5", fontWeight: "700", aspectRatio: "1.5", lineClamp: "2", spin: "1000",
  glass: "{ blur: 8 }", borderColors: `{ top: "#ff0000" }`, transition: "{ opacity: { duration: 200 } }",
  animation: "{ from: { opacity: 0 }, to: { opacity: 1 }, duration: 1000 }",
  backgroundLayers: `["#ff000080"]`, transformMatrix: "[1, 0, 0, 1, 5, 5]",
  filter: `"grayscale(1)"`, trackThickness: "6", flex: "2", wrap: "true", columns: "3", rows: `"auto 1fr"`,
  autoRows: "30", autoColumns: "30", gridColumn: `"span 2"`, gridRow: `"span 2"`, lineHeight: "1.5",
  textDecorationThickness: "2", textUnderlineOffset: "3",
  backdropFilter: `"blur(4px)"`, positionTryFallbacks: `"flip-block"`, fontFamily: `"monospace"`,
  fontVariantNumeric: `"tabular-nums"`, fontFeatureSettings: JSON.stringify(`"ss01" 1`),
  clipPath: JSON.stringify(`path("M0 0 L10 0 L10 10 Z")`),
  inline: "true", objectFit: `"cover"`, overflowX: `"auto"`, overflowY: `"scroll"`, appearance: `"none"`,
  accentColor: `"#ff0000"`, trackColor: `"#00ff00"`, writingMode: `"vertical-lr"`,
};

const HOST_RS = "native/crates/tarve-style/src/host.rs";
const hostText = read(HOST_RS);
/** tarve-style's host keys (host.rs `host_keys!`), by their Rust variant, in order. */
const hostVariants = new Map([...(/host_keys! \{([^}]*)\}/.exec(hostText)?.[1] ?? "").matchAll(/(\w+) "(\w+)",/g)].map(m => [m[1]!, m[2]!]));
export const HOST_KEYS: string[] = [...hostVariants.values()];
if (!HOST_KEYS.length) throw new Error(`${HOST_RS}: no host_keys! list`);

/**
 * The host keys `view!` and `style!` refuse at compile time (host.rs `MARKUP_REFUSALS`), each with
 * what markup writes instead and the line of host.rs naming it: the matrix has no instance of them,
 * on either side.
 */
export const MARKUP_REFUSALS = new Map<string, { why: string; line: number }>();
{
  const start = hostText.indexOf("pub const MARKUP_REFUSALS");
  if (start < 0) throw new Error(`${HOST_RS}: no MARKUP_REFUSALS`);
  const body = hostText.slice(start, hostText.indexOf("];", start));
  for (const m of body.matchAll(/\(HostKey::(\w+), (\w+)\)/g)) {
    const key = hostVariants.get(m[1]!);
    const text = new RegExp(`const ${m[2]}: &str = ("(?:[^"\\\\]|\\\\.)*");`).exec(hostText)?.[1];
    if (!key || !text) throw new Error(`${HOST_RS}: MARKUP_REFUSALS names ${m[1]} with ${m[2]}, which host_keys! or a const does not define`);
    MARKUP_REFUSALS.set(key, { why: JSON.parse(text), line: hostText.slice(0, start + m.index!).split("\n").length });
  }
  if (!MARKUP_REFUSALS.size) throw new Error(`${HOST_RS}: MARKUP_REFUSALS lists no key`);
}

/** Matrix instances left out on both sides, by surface, with why. */
export const MATRIX_LEFT_OUT: Record<string, { labels: string[]; why: string }> = {
  details: {
    labels: ["style.overflow=auto", "style.overflow=scroll", "style.overflowX", "style.overflowY", "class overflow-x-auto", "class overflow-y-auto", "class overflow-auto"],
    why: "TSX fails to render them: \"Duplicate node id: root/1\"",
  },
};

/** The value the matrix gives a host key (each written as JSON); a key markup refuses has none. */
export const hostSample = (key: string): unknown => {
  if (BY_KEY[key] === undefined) throw new Error(`rust/parity/lib/matrix.ts: host key ${key} has no matrix value${MARKUP_REFUSALS.has(key) ? " (markup refuses it: MARKUP_REFUSALS)" : ""}`);
  return JSON.parse(BY_KEY[key]);
};

const SCHEMA = new Set<string>(STYLE_KEYS);
const KIND = STYLE_KEY_KINDS as Record<string, string>;

/** A key's property type in a surface's TSX style: its string literals, and whether it takes a number. */
export interface TypedKey { literals: string[]; number: boolean; string: boolean }

/** One instance of the matrix: its label (`style.opacity`, `class p-4`) and what it gives the target. */
export interface MatrixEntry { label: string; key: string; value: string }

const enumValue = (key: string) => {
  const values = (STYLE_ENUMS as Record<string, readonly string[]>)[key];
  return values && JSON.stringify(values[1] ?? values[0]);
};

/**
 * The style entries for a surface whose TSX style type is `typed`: each schema key and host key with
 * its value (but the keys markup refuses, `MARKUP_REFUSALS`), each enum value the TSX type adds to a
 * schema key (`overflow: "auto"`), and each name of the type that is neither (`backgroundColor`),
 * valued from its type.
 */
export function styleEntries(typed: Map<string, TypedKey> | undefined): { entries: MatrixEntry[]; untyped: string[] } {
  const entries: MatrixEntry[] = [];
  const untyped: string[] = [];
  for (const key of [...STYLE_KEYS, ...HOST_KEYS.filter(key => !MARKUP_REFUSALS.has(key))]) {
    const value = BY_KEY[key] ?? (KIND[key] === "enum" ? enumValue(key) : BY_KIND[KIND[key]!]);
    if (value === undefined) throw new Error(`rust/parity/lib/matrix.ts: style key ${key} (${KIND[key] ?? "host"}) has no value: add one to BY_KEY`);
    entries.push({ label: `style.${key}`, key, value });
    const schemaValues = (STYLE_ENUMS as Record<string, readonly string[]>)[key];
    for (const literal of schemaValues ? typed?.get(key)?.literals ?? [] : []) {
      if (!schemaValues!.includes(literal)) entries.push({ label: `style.${key}=${literal}`, key, value: JSON.stringify(literal) });
    }
  }
  // A CSS name's literal: one the schema's enums lack (`space-between`, which the runtime maps),
  // else the longest, so not a default.
  const schemaLiterals = new Set(Object.values(STYLE_ENUMS as Record<string, readonly string[]>).flat());
  const pick = (literals: string[]) => [...literals].sort((a, b) => Number(schemaLiterals.has(a)) - Number(schemaLiterals.has(b)) || b.length - a.length || a.localeCompare(b))[0];
  for (const [key, type] of typed ?? []) {
    if (SCHEMA.has(key) || HOST_KEYS.includes(key)) continue;
    const value = type.literals.length ? JSON.stringify(pick(type.literals)) : type.number ? "6" : type.string && /color/i.test(key) ? `"#ff00ff"` : undefined;
    if (value === undefined) untyped.push(key);
    else entries.push({ label: `style.${key}`, key, value });
  }
  for (const entry of entries) if (entry.label.includes(",")) throw new Error(`matrix label ${entry.label} holds a comma (TARVE_PARITY_MATRIX_SKIP splits on them)`);
  return { entries, untyped };
}

/**
 * The keys of the object literal that follows `head` in `text`, at its top level: a key follows its
 * `{` or a `,`; strings, template literals, regular expressions and comments are skipped.
 */
function literalKeys(text: string, head: string): string[] {
  const start = text.indexOf(head);
  if (start < 0) throw new Error(`no ${head}`);
  const keys: string[] = [];
  let depth = 1, keyNext = true, last = "{";
  for (let i = start + head.length; i < text.length && depth > 0; i++) {
    const c = text[i]!;
    if (/\s/.test(c)) continue;
    if (c === "/" && text[i + 1] === "/") { i = text.indexOf("\n", i); continue; }
    if (c === "/" && text[i + 1] === "*") { i = text.indexOf("*/", i) + 1; continue; }
    if (depth === 1 && keyNext) {
      const key = /^(?:"([\w-]+)"|'([\w-]+)'|([A-Za-z_$][\w$]*))\s*:/.exec(text.slice(i));
      if (key) keys.push(key[1] ?? key[2] ?? key[3]!);
    }
    keyNext = false;
    if (c === '"' || c === "'" || c === "`") {
      for (i++; i < text.length && text[i] !== c; i++) if (text[i] === "\\") i++;
      last = c;
      continue;
    }
    if (c === "/" && "(,=:[!&|?{};".includes(last)) {
      let inClass = false;
      for (i++; i < text.length && (inClass || text[i] !== "/"); i++) {
        if (text[i] === "\\") i++;
        else if (text[i] === "[") inClass = true;
        else if (text[i] === "]") inClass = false;
      }
      last = "/";
      continue;
    }
    if ("{[(".includes(c)) depth++;
    else if ("}])".includes(c)) depth--;
    if ((c === "," || c === "{") && depth === 1) keyNext = true;
    last = c;
  }
  return keys;
}

/** The string literals of the Rust array that follows `head`. */
const rustStrings = (text: string, head: string) => {
  const start = text.indexOf(head);
  if (start < 0) throw new Error(`no ${head}`);
  return [...text.slice(start, text.indexOf("];", start)).matchAll(/"([^"]+)"/g)].map(m => m[1]!);
};

/** Values tried in order for a utility's family: the first whose class tw() turns into a style is its class. */
const CANDIDATES = ["", "4", "2", "red-500", "lg", "md", "50", "1", "0", "auto", "full", "none", "hidden", "spin", "sans", "bold", "tight", "wide",
  "normal", "solid", "pointer", "nowrap", "cover", "video", "linear", "[3px]", "1/2", "200", "75", "45", "12", "x-4", "sm", "xl"];

/** Classes a utility may need before it: none, then those whose style others change. */
const COMPANIONS = ["", "transition", "bg-gradient-to-r from-red-500", "border", "shadow", "ring"];

const isStyle = (cls: string) => Object.keys(tw(cls)).length > 0;

/**
 * One class of each family: each fixed class by the keys it writes, each utility with a value
 * (tarve_style::classes `PREFIXES`, tailwind.ts `HANDLERS` and its side forms), each variant (a
 * state or wrapper one, before `bg-red-500`), and the arbitrary, negative, theme and alpha forms.
 * The value of a utility is the first candidate tw() takes; a utility tw() takes none for (Rust's
 * own) gets `4`. `rustOnly` names the families tailwind.ts does not have.
 */
export function classFamilies(): { entries: MatrixEntry[]; rustOnly: string[] } {
  const rust = read("native/crates/tarve-style/src/classes/mod.rs");
  const ts = read("packages/core/src/tailwind.ts");
  const fixedBody = rust.slice(rust.indexOf("fn fixed("), rust.indexOf("\n}\n", rust.indexOf("fn fixed(")));
  const rustFixed = [...fixedBody.matchAll(/^\s+("[^"]+"(?:\s*\|\s*"[^"]+")*)\s*=>/gm)].flatMap(m => [...m[1]!.matchAll(/"([^"]+)"/g)].map(n => n[1]!));
  const tsFixed = literalKeys(ts, "const STATIC: Record<string, Out> = {");
  const rustPrefixes = rustStrings(rust, "const PREFIXES: &[&str] = &[");
  const tsPrefixes = [...literalKeys(ts, "const HANDLERS: Record<string, Handler> = {"),
    ...Object.keys(SIDES).filter(s => s).flatMap(s => [`p${s}`, `m${s}`]), ...Object.keys(LOGICAL_SIDES).flatMap(s => [`p${s}`, `m${s}`])];
  const rustVariants = [...rustStrings(rust, "const STATE_VARIANTS: [(&str, StyleKey);"), ...rustStrings(rust, "const WRAPPER_VARIANTS: [(&str, StyleKey);")];
  if (!rustFixed.length || !tsFixed.length || !rustPrefixes.length || !tsPrefixes.length || rustVariants.length < 30) throw new Error("rust/parity/lib/matrix.ts: a class table was not found");

  const entries: MatrixEntry[] = [];
  const rustOnly: string[] = [];
  const fixed = [...new Set([...tsFixed, ...rustFixed])];
  const seen = new Set<string>();
  for (const name of fixed) {
    const family = Object.keys(tw(name)).sort().join("+") || `rust:${name}`;
    if (seen.has(family)) continue;
    seen.add(family);
    if (!tsFixed.includes(name)) rustOnly.push(name);
    entries.push({ label: `class ${name}`, key: name, value: name });
  }
  const prefixes = [...new Set([...tsPrefixes, ...rustPrefixes])].sort((a, b) => b.length - a.length);
  const owner = (cls: string) => prefixes.find(p => cls === p || cls.startsWith(p + "-"));
  // A utility that only changes what another class set (`delay-200` a transition, `via-*` a
  // gradient) is given with that class first.
  const changes = (companion: string, cls: string) => JSON.stringify(tw(`${companion} ${cls}`.trim())) !== JSON.stringify(tw(companion));
  for (const prefix of [...new Set([...rustPrefixes, ...tsPrefixes])]) {
    const known = tsPrefixes.includes(prefix);
    let value: string | undefined = known ? undefined : `${prefix}-4`;
    if (!known) rustOnly.push(`${prefix}-*`);
    for (const companion of known ? COMPANIONS : []) {
      const found = CANDIDATES.map(v => v ? `${prefix}-${v}` : prefix).find(cls => !fixed.includes(cls) && owner(cls) === prefix && changes(companion, cls));
      if (found) { value = companion ? `${companion} ${found}` : found; break; }
    }
    if (value === undefined) throw new Error(`rust/parity/lib/matrix.ts: no candidate value makes a style of ${prefix}-*: add one to CANDIDATES`);
    entries.push({ label: `class ${value}`, key: prefix, value });
  }
  for (const variant of [...new Set([...Object.keys(STATE_VARIANTS), ...Object.keys(WRAPPER_VARIANTS), ...rustVariants])]) {
    if (!(variant in STATE_VARIANTS) && !(variant in WRAPPER_VARIANTS)) rustOnly.push(`${variant}:`);
    entries.push({ label: `class ${variant}:bg-red-500`, key: `${variant}:`, value: `${variant}:bg-red-500` });
  }
  for (const cls of ["w-[37px]", "bg-[#123456]", "-mt-2", "bg-primary", "bg-red-500/50"]) {
    if (isStyle(cls)) entries.push({ label: `class ${cls}`, key: cls, value: cls });
  }
  for (const entry of entries) if (entry.label.includes(",")) throw new Error(`matrix label ${entry.label} holds a comma`);
  return { entries, rustOnly };
}
