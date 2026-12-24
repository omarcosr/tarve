/**
 * CSS selectors over the Svelte DOM: `querySelector`/`matches` for Svelte's
 * runtime and actions, and the component `<style>` rules with combinators.
 */

export interface SelectorElement {
  readonly localName: string;
  readonly parentElement: SelectorElement | null;
  readonly previousElementSibling: SelectorElement | null;
  readonly nextElementSibling: SelectorElement | null;
  getAttribute(name: string): string | null;
  hasAttribute(name: string): boolean;
  /** `:checked` (inputs) and selected options. */
  readonly _isChecked: boolean;
  readonly _isDisabled: boolean;
}

/** What form, focus and tree pseudo-classes read beyond attributes: the DOM element has it, a bare stand-in does not. */
interface LiveElement extends SelectorElement {
  readonly value?: string;
  readonly indeterminate?: boolean;
  readonly options?: readonly SelectorElement[];
  readonly selectedOptions?: readonly SelectorElement[];
  readonly ownerDocument?: { readonly activeElement: SelectorElement | null };
  /** The user committed a change, or tried to submit its form (`:user-invalid`). */
  readonly _userValidity?: boolean;
  /** The value was last changed by the user, not by a script: `minlength`/`maxlength` count only then. */
  readonly _userEdited?: boolean;
}
const live = (element: SelectorElement) => element as LiveElement;

export type State = "hover" | "focus" | "focusVisible" | "active" | "focusWithin";

type AttributeTest = { name: string; operator?: "=" | "~=" | "|=" | "^=" | "$=" | "*="; value?: string; insensitive?: boolean };
type Pseudo =
  | { kind: "checked" | "disabled" | "enabled" | "first-child" | "last-child" | "only-child" | "empty" | "root" | "required" | "optional"
      | "first-of-type" | "last-of-type" | "only-of-type" | "placeholder-shown" | "indeterminate" | "default" | "read-only" | "read-write"
      | "valid" | "invalid" | "user-valid" | "user-invalid" | "in-range" | "out-of-range" | "open" | "any-link" | "never" }
  /** `of`: only the siblings matching it count (`:nth-child(2 of .item)`). */
  | { kind: "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type"; a: number; b: number; of?: Selector[] }
  | { kind: "lang"; ranges: string[] }
  | { kind: "dir"; dir: string }
  | { kind: "not" | "is" | "where"; list: Selector[] }
  /** `:has()`: relative selectors, each led by its combinator (descendant by default). */
  | { kind: "has"; list: { combinator: Combinator; selector: Selector }[] }
  /** User-interaction states: a style state for CSS rules; focus is known, the others never match a query. */
  | { kind: "state"; state: State };

export interface Compound {
  tag?: string;
  id?: string;
  classes: string[];
  attributes: AttributeTest[];
  pseudos: Pseudo[];
}

export type Combinator = " " | ">" | "+" | "~";

/**
 * Pseudo-elements a rule can style: generated content (`::before`/`::after`), an input's
 * `::placeholder`, the text selection and the scrollbar parts (`::-webkit-scrollbar`, `-thumb`, `-track`).
 */
export type PseudoElement = "before" | "after" | "placeholder" | "selection" | "-webkit-scrollbar" | "-webkit-scrollbar-thumb" | "-webkit-scrollbar-track"
  | "-webkit-slider-thumb" | "-moz-range-thumb" | "-webkit-slider-runnable-track" | "-moz-range-track" | "-moz-range-progress";
const PSEUDO_ELEMENTS = new Set<string>(["before", "after", "placeholder", "selection", "-webkit-scrollbar", "-webkit-scrollbar-thumb", "-webkit-scrollbar-track",
  "-webkit-slider-thumb", "-moz-range-thumb", "-webkit-slider-runnable-track", "-moz-range-track", "-moz-range-progress"]);

/** Compounds left to right, with the combinator before each but the first. */
export interface Selector {
  compounds: Compound[];
  combinators: Combinator[];
  specificity: number;
  /** `::before` / `::after` on the last compound: the rule styles generated content. */
  pseudoElement?: PseudoElement;
  /** A state of the pseudo-element itself (`::before:hover`), not of its element. */
  pseudoElementState?: State;
  /** What its pseudo-classes read, nested ones included (the bits below), worked out as it parses. */
  reads?: number;
}

const SIBLINGS = 1, EARLIER_SIBLINGS = 2, INHERITED = 4, FORMS = 8, FOCUS_IN_HAS = 16, FOCUS = 32, HAS = 64, /** `stateVariants` splits it. */ SPLITS = 128;

const STATES: Record<string, State> = {
  hover: "hover", focus: "focus", "focus-visible": "focusVisible", active: "active", "focus-within": "focusWithin",
};
const SIMPLE_PSEUDOS = new Set(["checked", "disabled", "enabled", "first-child", "last-child", "only-child", "empty", "root", "required", "optional",
  "first-of-type", "last-of-type", "only-of-type", "placeholder-shown", "indeterminate", "default", "read-only", "read-write",
  "valid", "invalid", "user-valid", "user-invalid", "in-range", "out-of-range", "open", "any-link"]);
/** No link is visited and the page URL has no fragment. */
const NEVER_PSEUDOS = new Set(["visited", "target", "target-within"]);
const IGNORED_PSEUDOS = new Set(["scope", "defined"]);

function nth(argument: string): { a: number; b: number } {
  const text = argument.replace(/\s+/g, "").toLowerCase();
  if (text === "odd") return { a: 2, b: 1 };
  if (text === "even") return { a: 2, b: 0 };
  const match = /^([+-]?\d*)n([+-]\d+)?$/.exec(text);
  if (match) {
    const a = match[1] === "" || match[1] === "+" ? 1 : match[1] === "-" ? -1 : Number(match[1]);
    return { a, b: Number(match[2] ?? 0) };
  }
  if (/^[+-]?\d+$/.test(text)) return { a: 0, b: Number(text) };
  throw new SyntaxError(`Unsupported :nth argument "${argument}"`);
}

/** Splits at top-level commas (not inside parentheses or brackets). */
function splitTopLevel(text: string, separator: string): string[] {
  const out: string[] = [];
  let depth = 0, start = 0, quote = "";
  for (let index = 0; index < text.length; index++) {
    const char = text[index]!;
    if (quote) { if (char === quote) quote = ""; continue; }
    if (char === "\"" || char === "'") quote = char;
    else if (char === "(" || char === "[") depth++;
    else if (char === ")" || char === "]") depth--;
    else if (char === separator && depth === 0) { out.push(text.slice(start, index)); start = index + 1; }
  }
  out.push(text.slice(start));
  return out.map(part => part.trim()).filter(Boolean);
}

// Identifiers may escape any character (`.md\:flex`, `.w-1\/2`, Tailwind's class names).
const IDENT = /^(?:-?(?:[_a-zA-Z\u00a0-\uffff]|\\[0-9a-fA-F]{1,6}\s?|\\[^\n0-9a-fA-F])(?:[-_a-zA-Z0-9\u00a0-\uffff]|\\[0-9a-fA-F]{1,6}\s?|\\[^\n0-9a-fA-F])*|\*)/;

/** An identifier as written, its escapes resolved (`md\:flex` is the class "md:flex"). */
function unescape(ident: string): string {
  return ident.replace(/\\([0-9a-fA-F]{1,6})\s?|\\(.)/g, (_, hex: string | undefined, char: string | undefined) => hex ? String.fromCodePoint(parseInt(hex, 16)) : char!);
}

function parseSelector(text: string): Selector {
  const compounds: Compound[] = [];
  const combinators: Combinator[] = [];
  let specificity = 0;
  let rest = text.trim();
  let current: Compound = { classes: [], attributes: [], pseudos: [] };
  let started = false;
  let pseudoElement: Selector["pseudoElement"];
  let pseudoElementState: State | undefined;
  let reads = 0;
  const finish = () => {
    if (!started) throw new SyntaxError(`Invalid selector "${text}"`);
    compounds.push(current);
    current = { classes: [], attributes: [], pseudos: [] };
    started = false;
  };
  while (rest.length) {
    const combinator = /^\s*([>+~])\s*|^\s+/.exec(rest);
    if (combinator && started) {
      finish();
      combinators.push((combinator[1] ?? " ") as Combinator);
      rest = rest.slice(combinator[0].length);
      continue;
    }
    const char = rest[0]!;
    if (char === "#" || char === ".") {
      const ident = IDENT.exec(rest.slice(1));
      if (!ident) throw new SyntaxError(`Invalid selector "${text}"`);
      if (char === "#") { current.id = unescape(ident[0]); specificity += 100; } else { current.classes.push(unescape(ident[0])); specificity += 10; }
      rest = rest.slice(1 + ident[0].length);
    } else if (char === "[") {
      const match = /^\[\s*([^\s~|^$*=\]]+)\s*(?:([~|^$*]?=)\s*(?:"([^"]*)"|'([^']*)'|([^\s\]]+))\s*(i)?\s*)?\]/.exec(rest);
      if (!match) throw new SyntaxError(`Invalid attribute selector in "${text}"`);
      current.attributes.push({ name: match[1]!.toLowerCase(), ...(match[2] ? { operator: match[2] as AttributeTest["operator"], value: match[3] ?? match[4] ?? match[5] ?? "" } : {}), ...(match[6] ? { insensitive: true } : {}) });
      specificity += 10;
      rest = rest.slice(match[0].length);
    } else if (char === ":") {
      const element = rest.startsWith("::");
      const ident = IDENT.exec(rest.slice(element ? 2 : 1));
      if (!ident) throw new SyntaxError(`Invalid pseudo-class in "${text}"`);
      const name = ident[0].toLowerCase();
      rest = rest.slice((element ? 2 : 1) + ident[0].length);
      let argument: string | undefined;
      if (rest[0] === "(") {
        let depth = 0, end = 0;
        for (; end < rest.length; end++) { if (rest[end] === "(") depth++; else if (rest[end] === ")" && --depth === 0) break; }
        argument = rest.slice(1, end);
        rest = rest.slice(end + 1);
      }
      if (element || name === "before" || name === "after") {
        if (!PSEUDO_ELEMENTS.has(name)) throw new SyntaxError(`Pseudo-element ::${name} is not supported`);
        pseudoElement = name as PseudoElement;
        specificity += 1;
        started = true;
        continue;
      }
      if (name === "global" && argument !== undefined) {
        // Svelte strips :global() when it compiles; a query may still carry one.
        rest = argument + rest;
        continue;
      }
      if (pseudoElement && STATES[name]) {
        pseudoElementState = STATES[name];
        specificity += 10;
        continue;
      }
      const count = current.pseudos.length;
      if (SIMPLE_PSEUDOS.has(name)) current.pseudos.push({ kind: name as never });
      else if (name === "link") current.pseudos.push({ kind: "any-link" });
      else if (NEVER_PSEUDOS.has(name)) current.pseudos.push({ kind: "never" });
      else if (name === "nth-child" || name === "nth-last-child" || name === "nth-of-type" || name === "nth-last-of-type") {
        const of = name === "nth-child" || name === "nth-last-child" ? /^([\s\S]*?)\s+of\s+([\s\S]+)$/i.exec(argument ?? "") : null;
        const list = of ? parseSelectorList(of[2]!) : undefined;
        current.pseudos.push({ kind: name, ...nth(of ? of[1]! : argument ?? ""), ...(list ? { of: list } : {}) });
        if (list) specificity += mostSpecific(list);
      } else if (name === "lang") {
        const ranges = splitTopLevel(argument ?? "", ",").map(range => /^(["'])([\s\S]*)\1$/.exec(range)?.[2] ?? unescape(range));
        if (!ranges.length) throw new SyntaxError(`Invalid :lang() in "${text}"`);
        current.pseudos.push({ kind: "lang", ranges });
      } else if (name === "dir") {
        if (!argument?.trim()) throw new SyntaxError(`Invalid :dir() in "${text}"`);
        current.pseudos.push({ kind: "dir", dir: argument.trim().toLowerCase() });
      } else if (name === "has") {
        current.pseudos.push({ kind: "has", list: splitTopLevel(argument ?? "", ",").map(part => {
          const lead = /^([>+~])\s*/.exec(part);
          return { combinator: (lead?.[1] ?? " ") as Combinator, selector: parseSelector(lead ? part.slice(lead[0].length) : part) };
        }) });
      } else if (name === "not" || name === "is" || name === "where") {
        current.pseudos.push({ kind: name, list: name === "not" ? parseSelectorList(argument ?? "") : parseForgiving(argument ?? "") });
      } else if (STATES[name]) current.pseudos.push({ kind: "state", state: STATES[name]! });
      else if (!IGNORED_PSEUDOS.has(name)) throw new SyntaxError(`Pseudo-class :${name} is not supported`);
      if (current.pseudos.length > count) reads |= pseudoReads(current.pseudos[count]!);
      if (name === "is" || name === "not" || name === "has") specificity += mostSpecific(nested(current.pseudos[count]!));
      else if (name !== "where") specificity += 10;
    } else {
      const ident = IDENT.exec(rest);
      if (!ident || started) throw new SyntaxError(`Invalid selector "${text}"`);
      if (ident[0] !== "*") { current.tag = ident[0].toLowerCase(); specificity += 1; }
      rest = rest.slice(ident[0].length);
    }
    started = true;
  }
  finish();
  const subject = compounds[compounds.length - 1]!;
  if (subject.pseudos.length && splitAt(subject) >= 0) reads |= SPLITS;
  return { compounds, combinators, specificity, reads, ...(pseudoElement ? { pseudoElement } : {}), ...(pseudoElementState ? { pseudoElementState } : {}) };
}

/** What `:is()`, `:not()`, `:has()` and the `of S` of `:nth-child()` count: their most specific selector's specificity. */
const mostSpecific = (list: readonly Selector[]) => list.reduce((most, selector) => Math.max(most, selector.specificity), 0);

const cache = new Map<string, Selector[]>();

/** A comma-separated selector list, parsed once. Throws SyntaxError for unsupported syntax. */
export function parseSelectorList(text: string): Selector[] {
  let list = cache.get(text);
  if (!list) {
    list = splitTopLevel(text, ",").map(parseSelector);
    if (cache.size > 1024) cache.clear();
    cache.set(text, list);
  }
  return list;
}

/** The selectors of `:is()` and `:where()`, which drop the ones they cannot read (`:where(:root, :host)`). */
function parseForgiving(text: string): Selector[] {
  return splitTopLevel(text, ",").flatMap(part => {
    try { return parseSelectorList(part); } catch { return []; }
  });
}

function attributeMatches(element: SelectorElement, test: AttributeTest): boolean {
  const actual = element.getAttribute(test.name);
  if (actual === null) return false;
  if (!test.operator) return true;
  const value = test.insensitive ? actual.toLowerCase() : actual;
  const expected = test.insensitive ? test.value!.toLowerCase() : test.value!;
  switch (test.operator) {
    case "=": return value === expected;
    case "~=": return value.split(/\s+/).includes(expected);
    case "|=": return value === expected || value.startsWith(expected + "-");
    case "^=": return expected !== "" && value.startsWith(expected);
    case "$=": return expected !== "" && value.endsWith(expected);
    case "*=": return expected !== "" && value.includes(expected);
  }
}

/**
 * How interaction states match. A set: a query's, where focus is the focused element's and the
 * other states are those listed. "any": a rule's subject, whose states native applies as style
 * states. "context": the rest of a rule (ancestors, siblings, `:has()`), where focus is the focused
 * element's and hover and active are native group states.
 */
export type States = ReadonlySet<string> | "any" | "context";

/** `element`'s 1-based index among its siblings: all of them, those of its type, or those matching `of`. */
function position(element: SelectorElement, fromEnd: boolean, ofType: boolean, of: Selector[] | undefined, states: States): number {
  let index = 1;
  for (let sibling = fromEnd ? element.nextElementSibling : element.previousElementSibling; sibling; sibling = fromEnd ? sibling.nextElementSibling : sibling.previousElementSibling) {
    const counted = sibling;
    if (ofType ? counted.localName === element.localName : !of || of.some(selector => selectorMatches(counted, selector, states))) index++;
  }
  return index;
}

/** No sibling before (or after) `element` has its type. */
function firstOfType(element: SelectorElement, fromEnd: boolean): boolean {
  for (let sibling = fromEnd ? element.nextElementSibling : element.previousElementSibling; sibling; sibling = fromEnd ? sibling.nextElementSibling : sibling.previousElementSibling) {
    if (sibling.localName === element.localName) return false;
  }
  return true;
}

function nthMatches(index: number, a: number, b: number): boolean {
  if (a === 0) return index === b;
  const n = (index - b) / a;
  return Number.isInteger(n) && n >= 0;
}

function focused(element: SelectorElement, within: boolean): boolean {
  let active = live(element).ownerDocument?.activeElement ?? null;
  if (!within) return active === element;
  for (; active; active = active.parentElement) if (active === element) return true;
  return false;
}

/** The language of `element`: its nearest `xml:lang` or `lang` attribute. */
function languageOf(element: SelectorElement): string | undefined {
  for (let current: SelectorElement | null = element; current; current = current.parentElement) {
    const language = current.getAttribute("xml:lang") ?? current.getAttribute("lang");
    if (language !== null) return language;
  }
  return undefined;
}

/** RFC 4647 extended filtering, as `:lang()` matches: `de-DE` takes `de-Latn-DE`, `*-CH` takes `fr-CH`. */
function languageMatches(language: string, range: string): boolean {
  const tag = language.toLowerCase().split("-"), wanted = range.toLowerCase().split("-");
  if (wanted[0] !== "*" && wanted[0] !== tag[0]) return false;
  let at = 1;
  for (const subtag of wanted.slice(1)) {
    if (subtag === "*") continue;
    for (;;) {
      if (at >= tag.length) return false;
      if (tag[at] === subtag) { at++; break; }
      if (tag[at]!.length === 1) return false;
      at++;
    }
  }
  return true;
}

/** `element`'s directionality: its or its nearest ancestor's `dir`, as Tarve lays it out (`auto` reads no text). */
function directionOf(element: SelectorElement): string {
  for (let current: SelectorElement | null = element; current; current = current.parentElement) {
    const dir = current.getAttribute("dir")?.toLowerCase();
    if (dir === "ltr" || dir === "rtl") return dir;
    if (current === element && dir !== "auto" && element.localName === "input" && inputType(element) === "tel") return "ltr";
  }
  return "ltr";
}

const INPUT_TYPES = new Set(["hidden", "text", "search", "tel", "url", "email", "password", "date", "month", "week", "time", "datetime-local", "number",
  "range", "color", "checkbox", "radio", "file", "submit", "image", "reset", "button"]);
/** Typed text: `placeholder`, `pattern`, `minlength` and `maxlength` apply. */
const TEXT_TYPES = new Set(["text", "search", "tel", "url", "email", "password"]);
/** The types `readonly` applies to. */
const EDITABLE_TYPES = new Set([...TEXT_TYPES, "number", "date", "month", "week", "time", "datetime-local"]);

/** An input's type: its `type` attribute, Text when that is missing or unknown. */
function inputType(element: SelectorElement): string {
  const type = element.getAttribute("type")?.toLowerCase() ?? "text";
  return INPUT_TYPES.has(type) ? type : "text";
}

const valueOf = (element: SelectorElement) => live(element).value ?? element.getAttribute("value") ?? "";
const submits = (button: SelectorElement) => { const type = button.getAttribute("type")?.toLowerCase(); return type !== "reset" && type !== "button"; };
const submitButton = (element: SelectorElement) => element.localName === "button" ? submits(element)
  : element.localName === "input" && (inputType(element) === "submit" || inputType(element) === "image");

function treeRoot(element: SelectorElement): SelectorElement {
  let root = element;
  while (root.parentElement) root = root.parentElement;
  return root;
}

/** The first descendant of `root`, in tree order, that passes `test`. */
function findDescendant(root: SelectorElement, test: (element: SelectorElement) => boolean): SelectorElement | undefined {
  for (const child of childrenOf(root)) {
    if (test(child)) return child;
    const found = findDescendant(child, test);
    if (found) return found;
  }
  return undefined;
}

/** The form `element` belongs to: the one its `form` attribute names, else its nearest form ancestor. */
function formOwner(element: SelectorElement): SelectorElement | null {
  const id = element.getAttribute("form");
  if (id !== null) {
    const named = findDescendant(treeRoot(element), candidate => candidate.getAttribute("id") === id);
    return named?.localName === "form" ? named : null;
  }
  for (let current = element.parentElement; current; current = current.parentElement) if (current.localName === "form") return current;
  return null;
}

/** The radio buttons in `radio`'s group: same name and form, in its tree; only itself without a name. */
export function radioGroup(radio: SelectorElement): SelectorElement[] {
  const name = radio.getAttribute("name");
  if (!name) return [radio];
  const form = formOwner(radio);
  const group: SelectorElement[] = [];
  findDescendant(treeRoot(radio), element => {
    if (element.localName === "input" && element.getAttribute("name") === name && inputType(element) === "radio" && formOwner(element) === form) group.push(element);
    return false;
  });
  return group.length ? group : [radio];
}

/** A candidate for constraint validation: an enabled, editable form control outside a datalist. */
function candidate(element: SelectorElement): boolean {
  const tag = element.localName;
  if (tag === "input") {
    const type = inputType(element);
    if (type === "hidden" || type === "reset" || type === "button" || (EDITABLE_TYPES.has(type) && element.hasAttribute("readonly"))) return false;
  } else if (tag === "button") {
    if (!submits(element)) return false;
  } else if (tag === "textarea") {
    if (element.hasAttribute("readonly")) return false;
  } else if (tag !== "select") return false;
  if (element._isDisabled) return false;
  for (let current = element.parentElement; current; current = current.parentElement) if (current.localName === "datalist") return false;
  return true;
}

const DAY = 86400000;
/** A date as ms since 1970, if it is one. */
function dayOf(year: number, month: number, day: number): number | undefined {
  const date = new Date(0);
  date.setUTCFullYear(year, month - 1, day);
  return year >= 1 && date.getUTCMonth() === month - 1 && date.getUTCDate() === day ? date.getTime() : undefined;
}
function timeOf(text: string): number | undefined {
  const match = /^(\d\d):(\d\d)(?::(\d\d)(?:\.(\d{1,3}))?)?$/.exec(text);
  if (!match) return undefined;
  const hours = Number(match[1]), minutes = Number(match[2]), seconds = Number(match[3] ?? 0);
  return hours < 24 && minutes < 60 && seconds < 60 ? ((hours * 60 + minutes) * 60 + seconds) * 1000 + Number((match[4] ?? "").padEnd(3, "0")) : undefined;
}
function weekOf(text: string): number | undefined {
  const match = /^(\d{4,})-W(\d\d)$/.exec(text);
  const january4 = match ? dayOf(Number(match[1]), 1, 4) : undefined;
  if (january4 === undefined) return undefined;
  const monday = january4 - ((new Date(january4).getUTCDay() + 6) % 7) * DAY;
  const week = Number(match![2]), weeks = Math.floor((dayOf(Number(match![1]), 12, 28)! - monday) / (7 * DAY)) + 1;
  return week >= 1 && week <= weeks ? monday + (week - 1) * 7 * DAY : undefined;
}
const FLOAT = /^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?$/;

interface Numeric { parse(text: string): number | undefined; step: number; scale: number; base?: number }
/** Number, date and time input values as numbers, with each type's default step, the step's unit and its default base. */
const NUMERIC: Record<string, Numeric> = {
  number: { parse: text => FLOAT.test(text) ? Number(text) : undefined, step: 1, scale: 1 },
  date: { parse: text => { const match = /^(\d{4,})-(\d\d)-(\d\d)$/.exec(text); return match ? dayOf(Number(match[1]), Number(match[2]), Number(match[3])) : undefined; }, step: 1, scale: DAY },
  month: { parse: text => { const match = /^(\d{4,})-(\d\d)$/.exec(text); const year = Number(match?.[1]), month = Number(match?.[2]); return match && year >= 1 && month >= 1 && month <= 12 ? (year - 1970) * 12 + month - 1 : undefined; }, step: 1, scale: 1 },
  week: { parse: weekOf, step: 1, scale: 7 * DAY, base: -259200000 },
  time: { parse: timeOf, step: 60, scale: 1000 },
  "datetime-local": { parse: text => { const match = /^(\d{4,})-(\d\d)-(\d\d)[T ](.+)$/.exec(text); const day = match ? dayOf(Number(match[1]), Number(match[2]), Number(match[3])) : undefined; const time = match ? timeOf(match[4]!) : undefined; return day !== undefined && time !== undefined ? day + time : undefined; }, step: 60, scale: 1000 },
};
const limit = (element: SelectorElement, name: string, kind: Numeric) => { const text = element.getAttribute(name); return text === null ? undefined : kind.parse(text); };

/** Below `min` or above `max`; outside both for a time range that wraps past midnight (`min` after `max`). */
function outOfRange(element: SelectorElement, type: string, kind: Numeric, value: number): boolean {
  const min = limit(element, "min", kind), max = limit(element, "max", kind);
  const under = min !== undefined && value < min, over = max !== undefined && value > max;
  return type === "time" && min !== undefined && max !== undefined && min > max ? under && over : under || over;
}

/** `value` is off the steps of `element`: `step` (or the type's) from `min`, else from the default value. */
function stepMismatch(element: SelectorElement, kind: Numeric, value: number): boolean {
  const attribute = element.getAttribute("step");
  if (attribute?.trim().toLowerCase() === "any") return false;
  const parsed = attribute === null ? undefined : NUMERIC.number!.parse(attribute.trim());
  const step = (parsed !== undefined && parsed > 0 ? parsed : kind.step) * kind.scale;
  const steps = (value - (limit(element, "min", kind) ?? limit(element, "value", kind) ?? kind.base ?? 0)) / step;
  // Doubles miss decimal steps by an ulp (0.3 / 0.1).
  return Math.abs(steps - Math.round(steps)) > 1e-9 * Math.max(1, Math.abs(steps));
}

const EMAIL = /^[a-zA-Z0-9.!#$%&'*+/=?^_`{|}~-]+@[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?)*$/;
const patterns = new Map<string, RegExp | null>();
function patternMismatch(element: SelectorElement, values: string[]): boolean {
  const pattern = element.getAttribute("pattern");
  if (pattern === null) return false;
  let regexp = patterns.get(pattern);
  if (regexp === undefined) {
    // Compiled as browsers do: a pattern the `v` flag rejects constrains nothing.
    try { regexp = new RegExp(`^(?:${pattern})$`, "v"); } catch { regexp = null; }
    patterns.set(pattern, regexp);
  }
  const compiled = regexp;
  return !!compiled && values.some(value => !compiled.test(value));
}

const NON_NEGATIVE = /^[\t\n\f\r ]*\+?(\d+)/;
function tooLongOrShort(element: SelectorElement, value: string): boolean {
  if (!live(element)._userEdited) return false;
  const max = NON_NEGATIVE.exec(element.getAttribute("maxlength") ?? ""), min = NON_NEGATIVE.exec(element.getAttribute("minlength") ?? "");
  return (!!max && value.length > Number(max[1])) || (!!min && value !== "" && value.length < Number(min[1]));
}

/** A required select shows no option, or only its placeholder (a first option with an empty value). */
function selectMissing(select: SelectorElement): boolean {
  const selected = live(select).selectedOptions ?? [];
  if (!selected.length) return true;
  if (select.hasAttribute("multiple") || Number(select.getAttribute("size") ?? 1) > 1) return false;
  const first = live(select).options?.[0];
  return !!first && selected[0] === first && first.parentElement === select && valueOf(first) === "";
}

/** Whether a candidate for constraint validation breaks a constraint: required, type, pattern, range, step, length. */
function suffering(element: SelectorElement): boolean {
  const tag = element.localName;
  const required = element.hasAttribute("required");
  if (tag === "button") return false;
  if (tag === "select") return required && selectMissing(element);
  const value = valueOf(element);
  if (tag === "textarea") return (required && value === "") || tooLongOrShort(element, value);
  const type = inputType(element);
  if (type === "checkbox") return required && !element._isChecked;
  if (type === "radio") {
    const group = radioGroup(element);
    return group.some(radio => radio.hasAttribute("required")) && !group.some(radio => radio._isChecked);
  }
  if (type === "submit" || type === "image" || type === "range" || type === "color") return false;
  if (value === "") return required;
  const kind = NUMERIC[type];
  if (kind) {
    const number = kind.parse(value);
    // A script's value the type cannot hold is sanitized to ""; one the user typed is bad input.
    if (number === undefined) return live(element)._userEdited ? true : required;
    return outOfRange(element, type, kind, number) || stepMismatch(element, kind, number);
  }
  if (type === "file") return false;
  const values = type !== "email" ? [value] : element.hasAttribute("multiple") ? value.split(",").map(part => part.trim()) : [value.trim()];
  if (type === "email" && !values.every(address => EMAIL.test(address))) return true;
  if (type === "url" && !URL.canParse(value.trim())) return true;
  return patternMismatch(element, values) || tooLongOrShort(element, value);
}

/** true for `:valid`, false for `:invalid`, undefined for neither; a form or fieldset is invalid while a control in it is. */
function validity(element: SelectorElement): boolean | undefined {
  const tag = element.localName;
  if (tag === "form" || tag === "fieldset") {
    return !findDescendant(element, control => candidate(control) && (tag === "fieldset" || formOwner(control) === element) && suffering(control));
  }
  return candidate(element) ? !suffering(element) : undefined;
}

/** true for `:in-range`, false for `:out-of-range`, undefined for an input without range limits. */
function inRange(element: SelectorElement): boolean | undefined {
  if (element.localName !== "input" || !candidate(element)) return undefined;
  const type = inputType(element);
  if (type === "range") return true;
  const kind = NUMERIC[type];
  if (!kind || (limit(element, "min", kind) === undefined && limit(element, "max", kind) === undefined)) return undefined;
  const value = kind.parse(valueOf(element));
  return value === undefined || !outOfRange(element, type, kind, value);
}

function placeholderShown(element: SelectorElement): boolean {
  const tag = element.localName;
  if (tag !== "textarea" && (tag !== "input" || !(TEXT_TYPES.has(inputType(element)) || inputType(element) === "number"))) return false;
  const placeholder = element.getAttribute("placeholder");
  return !!placeholder && /[^\r\n]/.test(placeholder) && valueOf(element) === "";
}

function indeterminate(element: SelectorElement): boolean {
  if (element.localName === "progress") return !element.hasAttribute("value");
  if (element.localName !== "input") return false;
  const type = inputType(element);
  if (type === "checkbox") return live(element).indeterminate === true;
  return type === "radio" && !radioGroup(element).some(radio => radio._isChecked);
}

/** `:default`: a checkbox or radio checked by default, an option selected by default, or its form's first submit button. */
function isDefault(element: SelectorElement): boolean {
  if (element.localName === "option") return element.hasAttribute("selected");
  const type = element.localName === "input" ? inputType(element) : undefined;
  if (type === "checkbox" || type === "radio") return element.hasAttribute("checked");
  if (!submitButton(element)) return false;
  const form = formOwner(element);
  return !!form && findDescendant(form, button => submitButton(button) && formOwner(button) === form) === element;
}

/** `:read-write`: a text field the user can edit, or editable content (`contenteditable`). */
function readWrite(element: SelectorElement): boolean {
  if (element.localName === "input") return EDITABLE_TYPES.has(inputType(element)) && !element.hasAttribute("readonly") && !element._isDisabled;
  if (element.localName === "textarea") return !element.hasAttribute("readonly") && !element._isDisabled;
  for (let current: SelectorElement | null = element; current; current = current.parentElement) {
    const editable = current.getAttribute("contenteditable")?.toLowerCase();
    if (editable === "" || editable === "true" || editable === "plaintext-only") return true;
    if (editable === "false") return false;
  }
  return false;
}

/** Whether `element` matches `compound`, its interaction states taken as `states` says. */
function compoundMatches(element: SelectorElement, compound: Compound, states: States): boolean {
  if (compound.tag && compound.tag !== element.localName.toLowerCase()) return false;
  if (compound.id !== undefined && element.getAttribute("id") !== compound.id) return false;
  if (compound.classes.length) {
    const classes = (element.getAttribute("class") ?? "").split(/\s+/);
    for (const name of compound.classes) if (!classes.includes(name)) return false;
  }
  for (const test of compound.attributes) if (!attributeMatches(element, test)) return false;
  for (const pseudo of compound.pseudos) {
    switch (pseudo.kind) {
      case "checked": if (!element._isChecked) return false; break;
      case "disabled": if (!element._isDisabled) return false; break;
      case "enabled": if (element._isDisabled) return false; break;
      case "required": if (!element.hasAttribute("required")) return false; break;
      case "optional": if (element.hasAttribute("required")) return false; break;
      case "first-child": if (element.previousElementSibling) return false; break;
      case "last-child": if (element.nextElementSibling) return false; break;
      case "only-child": if (element.previousElementSibling || element.nextElementSibling) return false; break;
      case "empty": if ((element as unknown as { firstChild: unknown }).firstChild) return false; break;
      case "root": if (element.parentElement) return false; break;
      case "first-of-type": if (!firstOfType(element, false)) return false; break;
      case "last-of-type": if (!firstOfType(element, true)) return false; break;
      case "only-of-type": if (!firstOfType(element, false) || !firstOfType(element, true)) return false; break;
      case "nth-child": case "nth-last-child": case "nth-of-type": case "nth-last-of-type": {
        if (pseudo.of && !pseudo.of.some(selector => selectorMatches(element, selector, states))) return false;
        const fromEnd = pseudo.kind === "nth-last-child" || pseudo.kind === "nth-last-of-type";
        if (!nthMatches(position(element, fromEnd, pseudo.kind.endsWith("of-type"), pseudo.of, states), pseudo.a, pseudo.b)) return false;
        break;
      }
      case "placeholder-shown": if (!placeholderShown(element)) return false; break;
      case "indeterminate": if (!indeterminate(element)) return false; break;
      case "default": if (!isDefault(element)) return false; break;
      case "read-write": if (!readWrite(element)) return false; break;
      case "read-only": if (readWrite(element)) return false; break;
      case "valid": case "invalid": if (validity(element) !== (pseudo.kind === "valid")) return false; break;
      case "user-valid": case "user-invalid": if (!live(element)._userValidity || validity(element) !== (pseudo.kind === "user-valid")) return false; break;
      case "in-range": case "out-of-range": if (inRange(element) !== (pseudo.kind === "in-range")) return false; break;
      case "open": if ((element.localName !== "details" && element.localName !== "dialog") || !element.hasAttribute("open")) return false; break;
      case "any-link": if ((element.localName !== "a" && element.localName !== "area") || !element.hasAttribute("href")) return false; break;
      case "never": return false;
      case "lang": {
        const language = languageOf(element);
        if (language === undefined || !pseudo.ranges.some(range => languageMatches(language, range))) return false;
        break;
      }
      case "dir": if (directionOf(element) !== pseudo.dir) return false; break;
      case "not": if (pseudo.list.some(selector => selectorMatches(element, selector, states))) return false; break;
      case "is": case "where": if (!pseudo.list.some(selector => selectorMatches(element, selector, states))) return false; break;
      case "has": {
        const around = states === "any" ? "context" : states;
        if (!pseudo.list.some(relative => hasMatch(element, relative.combinator, relative.selector, around))) return false;
        break;
      }
      case "state":
        if (pseudo.state === "focus" || pseudo.state === "focusWithin") { if (states !== "any" && !focused(element, pseudo.state === "focusWithin")) return false; }
        else if (typeof states !== "string" && !states.has(pseudo.state)) return false;
        break;
    }
  }
  return true;
}

/** Children of an element, for `:has()` (the DOM element exposes `children`). */
function childrenOf(element: SelectorElement): SelectorElement[] {
  return (element as unknown as { children?: SelectorElement[] }).children ?? [];
}

function hasMatch(element: SelectorElement, combinator: Combinator, selector: Selector, states: States): boolean {
  const matches = (candidate: SelectorElement) => selectorMatches(candidate, selector, states);
  if (combinator === "+") { const next = element.nextElementSibling; return !!next && matches(next); }
  if (combinator === "~") {
    for (let next = element.nextElementSibling; next; next = next.nextElementSibling) if (matches(next)) return true;
    return false;
  }
  if (combinator === ">") return childrenOf(element).some(matches);
  const visit = (node: SelectorElement): boolean => childrenOf(node).some(child => matches(child) || visit(child));
  return visit(element);
}

function matchFrom(element: SelectorElement, selector: Selector, index: number, states: States): boolean {
  if (!compoundMatches(element, selector.compounds[index]!, states)) return false;
  if (index === 0) return true;
  const around = states === "any" ? "context" : states;
  const combinator = selector.combinators[index - 1]!;
  if (combinator === ">") {
    const parent = element.parentElement;
    return !!parent && matchFrom(parent, selector, index - 1, around);
  }
  if (combinator === "+") {
    const previous = element.previousElementSibling;
    return !!previous && matchFrom(previous, selector, index - 1, around);
  }
  if (combinator === "~") {
    for (let previous = element.previousElementSibling; previous; previous = previous.previousElementSibling) {
      if (matchFrom(previous, selector, index - 1, around)) return true;
    }
    return false;
  }
  for (let ancestor = element.parentElement; ancestor; ancestor = ancestor.parentElement) {
    if (matchFrom(ancestor, selector, index - 1, around)) return true;
  }
  return false;
}

const NO_STATES: ReadonlySet<string> = new Set();

/** `element.matches(selector)`: `:focus` and `:focus-within` follow the focused element; hover, active and focus-visible never match a query. */
export function selectorMatches(element: SelectorElement, selector: Selector, states: States = NO_STATES): boolean {
  return matchFrom(element, selector, selector.compounds.length - 1, states);
}

export function matchesList(element: SelectorElement, text: string): boolean {
  return parseSelectorList(text).some(selector => selectorMatches(element, selector));
}

/** The interaction state a rule's last compound requires (`button:hover` → "hover"), if any. */
export function ruleState(selector: Selector): State | undefined {
  const last = selector.compounds[selector.compounds.length - 1]!;
  for (const pseudo of last.pseudos) if (pseudo.kind === "state") return pseudo.state;
  return undefined;
}

/**
 * The state an ancestor compound requires that script cannot read (`.card:hover .title` → "hover"),
 * with the index of that compound and whether the subject is inside it (`" "`/`>` all the way);
 * undefined when none does. Focus and focus-within are read in script.
 */
export function ancestorState(selector: Selector): { state: "hover" | "active" | "focusVisible"; index: number; inside: boolean } | undefined {
  for (let index = selector.compounds.length - 2; index >= 0; index--) {
    let state: "hover" | "active" | "focusVisible" | undefined;
    for (const pseudo of selector.compounds[index]!.pseudos) {
      if (pseudo.kind !== "state" || pseudo.state === "focus" || pseudo.state === "focusWithin") continue;
      if (pseudo.state === "focusVisible" || !state) state = pseudo.state;
    }
    if (state) return { state, index, inside: selector.combinators.slice(index).every(combinator => combinator === " " || combinator === ">") };
  }
  return undefined;
}

/**
 * `selector` without the `:not(:hover)` of its subject and the states it names, which native, not
 * script, tells; a subject that also requires a state keeps them, and matches in none.
 */
export function withoutNegatedStates(selector: Selector): { selector: Selector; unless?: State[] } {
  const index = selector.compounds.length - 1, last = selector.compounds[index]!;
  if (ruleState(selector)) return { selector };
  const unless: State[] = [];
  const pseudos = last.pseudos.filter(pseudo => {
    if (pseudo.kind !== "not") return true;
    const states = pseudo.list.map(item => {
      const only = item.compounds.length === 1 ? item.compounds[0]! : undefined;
      const state = only && !only.tag && only.id === undefined && !only.classes.length && !only.attributes.length && only.pseudos.length === 1 ? only.pseudos[0]! : undefined;
      return state?.kind === "state" ? state.state : undefined;
    });
    if (states.includes(undefined)) return true;
    unless.push(...states as State[]);
    return false;
  });
  return unless.length ? { selector: { ...selector, compounds: [...selector.compounds.slice(0, index), { ...last, pseudos }] }, unless } : { selector };
}

const NONE: readonly Selector[] = [];
function nested(pseudo: Pseudo): readonly Selector[] {
  if (pseudo.kind === "not" || pseudo.kind === "is" || pseudo.kind === "where") return pseudo.list;
  if (pseudo.kind === "has") return pseudo.list.map(relative => relative.selector);
  return "of" in pseudo && pseudo.of ? pseudo.of : NONE;
}

/** Whether any pseudo-class of `selector`, nested ones (`:not()`, `:has()`, `:nth-child(of)`) included, passes `test`. */
function anyPseudo(selector: Selector, test: (pseudo: Pseudo) => boolean): boolean {
  return selector.compounds.some(compound => compound.pseudos.some(pseudo => test(pseudo) || nested(pseudo).some(inner => anyPseudo(inner, test))));
}

const isState = (pseudo: Pseudo) => pseudo.kind === "state";
const readsFocus = (pseudo: Pseudo) => pseudo.kind === "state" && (pseudo.state === "focus" || pseudo.state === "focusWithin");
const readsStateIn = (pseudo: Pseudo, test: (pseudo: Pseudo) => boolean) => test(pseudo)
  || ((pseudo.kind === "not" || pseudo.kind === "is" || pseudo.kind === "where") && pseudo.list.some(item => anyPseudo(item, test)));

/** Whether a selector reads an element's descendants or later siblings (`:has()`). */
export function usesHas(selector: Selector): boolean {
  return ((selector.reads ?? 0) & HAS) !== 0;
}

function merge(into: Compound, part: Compound): Compound | undefined {
  if ((into.tag && part.tag && into.tag !== part.tag) || (into.id !== undefined && part.id !== undefined && into.id !== part.id)) return undefined;
  return {
    tag: into.tag ?? part.tag, id: into.id ?? part.id, classes: [...into.classes, ...part.classes],
    attributes: [...into.attributes, ...part.attributes], pseudos: [...into.pseudos, ...part.pseudos],
  };
}

/**
 * A rule's selectors with each subject holding `:is(:hover, :focus)` as the selectors `X:hover` and
 * `X:focus`: native applies one state style at a time. `:is()` arguments of several compounds stay
 * inside an `:is()`. The list itself when none holds one.
 */
export function stateVariants(list: Selector[]): Selector[] {
  return list.some(selector => ((selector.reads ?? 0) & SPLITS) !== 0) ? list.flatMap(split) : list;
}

/** The index of the subject's `:is()`/`:where()` with a state in an argument of one compound, else -1. */
function splitAt(subject: Compound): number {
  return subject.pseudos.findIndex(pseudo => (pseudo.kind === "is" || pseudo.kind === "where") && pseudo.list.some(item => item.compounds.length === 1 && anyPseudo(item, isState)));
}

function split(selector: Selector): Selector[] {
  const last = selector.compounds.length - 1;
  const subject = selector.compounds[last]!;
  const at = splitAt(subject);
  if (at < 0) return [selector];
  const pseudo = subject.pseudos[at] as { kind: "is" | "where"; list: Selector[] };
  const rest: Compound = { ...subject, pseudos: subject.pseudos.filter((_, index) => index !== at) };
  return pseudo.list.flatMap(item => {
    const compound = item.compounds.length === 1 ? merge(rest, item.compounds[0]!) : { ...rest, pseudos: [...rest.pseudos, { kind: pseudo.kind, list: [item] }] };
    return compound ? split({ ...selector, compounds: [...selector.compounds.slice(0, last), compound] }) : [];
  });
}

const SIBLING_PSEUDOS = new Set(["first-child", "last-child", "only-child", "nth-child", "nth-last-child", "nth-of-type", "nth-last-of-type",
  "first-of-type", "last-of-type", "only-of-type", "empty"]);
const INHERITED_PSEUDOS = new Set(["lang", "dir", "read-only", "read-write"]);
const FORM_PSEUDOS = new Set(["checked", "placeholder-shown", "indeterminate", "valid", "invalid", "user-valid", "user-invalid", "in-range", "out-of-range"]);

/**
 * What a selector's pseudo-classes read beyond its element's own attributes, for the restyles a change
 * needs: sibling positions (`:nth-child()`, `:first-of-type`), siblings before it (`:nth-child(… of S)`),
 * what ancestors pass down (`lang`, `dir`, `contenteditable`), form state, and focus inside `:has()`.
 */
export function selectorReads(selector: Selector): { readonly siblings: boolean; readonly earlierSiblings: boolean; readonly inherited: boolean; readonly forms: boolean; readonly focusHas: boolean } {
  const reads = selector.reads ?? 0;
  if (!reads) return NO_READS;
  return {
    siblings: (reads & SIBLINGS) !== 0, earlierSiblings: (reads & EARLIER_SIBLINGS) !== 0, inherited: (reads & INHERITED) !== 0,
    forms: (reads & FORMS) !== 0, focusHas: (reads & FOCUS_IN_HAS) !== 0,
  };
}
const NO_READS = { siblings: false, earlierSiblings: false, inherited: false, forms: false, focusHas: false } as const;

/** The `Selector.reads` bits of one pseudo-class, with those of the selectors inside it. */
function pseudoReads(pseudo: Pseudo): number {
  let reads = SIBLING_PSEUDOS.has(pseudo.kind) ? SIBLINGS : INHERITED_PSEUDOS.has(pseudo.kind) ? INHERITED : FORM_PSEUDOS.has(pseudo.kind) ? FORMS : 0;
  if (readsFocus(pseudo)) reads |= FOCUS;
  if ("of" in pseudo && pseudo.of) reads |= EARLIER_SIBLINGS;
  if (pseudo.kind === "has") {
    reads |= HAS;
    for (const relative of pseudo.list) {
      const inner = relative.selector.reads ?? 0;
      reads |= inner | (inner & FOCUS ? FOCUS_IN_HAS : 0);
    }
  } else for (const inner of nested(pseudo)) reads |= inner.reads ?? 0;
  return reads & ~SPLITS;
}

/** A compound of a rule that reads state script follows (focus, form state, `:has()`), at `index` of `selector`. */
export interface StateAnchor {
  selector: Selector;
  index: number;
  /** Each compound of `selector` as a selector, without the pseudo-classes reading such state: it may match before or after a change. */
  compounds: Selector[];
}
const NO_ANCHORS: readonly StateAnchor[] = [];
const isValidity = (pseudo: Pseudo) => pseudo.kind === "valid" || pseudo.kind === "invalid";
const isHas = (pseudo: Pseudo) => pseudo.kind === "has";
const changing = (pseudo: Pseudo) => pseudo.kind === "state" || pseudo.kind === "has" || FORM_PSEUDOS.has(pseudo.kind);

/**
 * The compounds of `selector` that read `what` of their element, directly or in `:not()`/`:is()`
 * (`.field:focus-within .label` → `.field`; "validity": `:valid`/`:invalid`, which a form or fieldset
 * takes from its controls): when it changes on an element matching one, the rule restyles what its
 * combinators reach from there. `subject`: the subject's compound counts too.
 */
export function stateAnchors(selector: Selector, what: "focus" | "validity" | "has", subject: boolean): readonly StateAnchor[] {
  if (!((selector.reads ?? 0) & (what === "focus" ? FOCUS : what === "validity" ? FORMS : HAS))) return NO_ANCHORS;
  const test = what === "focus" ? readsFocus : what === "validity" ? isValidity : isHas;
  const last = selector.compounds.length - 1;
  let compounds: Selector[] | undefined;
  const anchors: StateAnchor[] = [];
  selector.compounds.forEach((compound, index) => {
    if ((index < last || subject) && compound.pseudos.some(pseudo => readsStateIn(pseudo, test))) {
      compounds ??= selector.compounds.map(compound => ({
        compounds: [{ ...compound, pseudos: compound.pseudos.filter(pseudo => !readsStateIn(pseudo, changing)) }], combinators: [], specificity: 0,
      }));
      anchors.push({ selector, index, compounds });
    }
  });
  return anchors;
}

/** Bits of `formState`. */
export const CHECKED = 1, VALIDITY = 2 | 4;

/** The form state of a control that pseudo-classes read: `:checked`, `:valid`/`:invalid`, `:in-range`, `:placeholder-shown`, `:indeterminate`, `:user-invalid`. */
export function formState(element: SelectorElement): number {
  const range = inRange(element);
  return (element._isChecked ? CHECKED : 0) | validityState(element) | (range === undefined ? 0 : range ? 8 : 16)
    | (placeholderShown(element) ? 32 : 0) | (indeterminate(element) ? 64 : 0) | (live(element)._userValidity ? 128 : 0);
}

/** The `VALIDITY` bits of `formState`. */
export function validityState(element: SelectorElement): number {
  const valid = validity(element);
  return valid === undefined ? 0 : valid ? 2 : 4;
}
