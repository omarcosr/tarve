import { acceptsStyle } from "@tarve/core";
import { checkDeclaration, cssStyle, type CssRule } from "./css";
import { parseCondition, parseMedia } from "./media";
import { parseSelectorList } from "./selectors";

/** Comments, and the strings that may hold what looks like one. */
const COMMENTS = /("(?:[^"\\]|\\[\s\S])*"|'(?:[^'\\]|\\[\s\S])*')|\/\*[\s\S]*?\*\//g;
/** Tailwind and build-time directives a sheet may carry: nothing of theirs is lost, so no warning. */
const TAILWIND_DIRECTIVE = /^@(?:import\s+["']tailwindcss[^"']*["']|source|plugin|config|custom-variant|variant|reference|tailwind|charset)\b/;

interface Declaration { name: string; value: string; important: boolean }
/** One statement of a block, in order: a declaration, a nested block, or an at-rule without one. */
type Statement = Declaration | { prelude: string; body?: string };

/** The statements of a block or sheet; strings, parentheses and the braces of a custom property's value are text. */
function statements(text: string): Statement[] {
  const out: Statement[] = [];
  let start = 0, depth = 0, braces = 0, quote = "";
  const flush = (end: number) => {
    const chunk = text.slice(start, end).trim();
    if (!chunk) return;
    if (chunk[0] === "@") { out.push({ prelude: chunk }); return; }
    const colon = chunk.indexOf(":");
    if (colon < 0) return;
    const property = chunk.slice(0, colon).trim();
    const name = property.startsWith("--") ? property : property.toLowerCase();
    const written = chunk.slice(colon + 1).trim();
    const value = written.replace(/\s*!\s*important\s*$/i, "");
    if (name && value) out.push({ name, value, important: value !== written });
  };
  for (let at = 0; at < text.length; at++) {
    const char = text[at]!;
    if (char === "\\") { at++; continue; }
    if (quote) { if (char === quote) quote = ""; continue; }
    if (char === '"' || char === "'") quote = char;
    else if (char === "(" || char === "[") depth++;
    else if (char === ")" || char === "]") depth = Math.max(0, depth - 1);
    else if (depth > 0) continue;
    else if (braces > 0) { if (char === "{") braces++; else if (char === "}") braces--; }
    else if (char === ";") { flush(at); start = at + 1; }
    else if (char === "{") {
      if (/^\s*--[\w-]+\s*:/.test(text.slice(start, at))) { braces = 1; continue; }
      const prelude = text.slice(start, at).trim();
      const end = closing(text, at + 1);
      out.push({ prelude, body: text.slice(at + 1, end) });
      at = end;
      start = end + 1;
    }
  }
  flush(text.length);
  return out;
}

/** Where the block opened before `from` closes, or the end of the text. */
function closing(text: string, from: number): number {
  let depth = 1, quote = "";
  for (let at = from; at < text.length; at++) {
    const char = text[at]!;
    if (char === "\\") { at++; continue; }
    if (quote) { if (char === quote) quote = ""; continue; }
    if (char === '"' || char === "'") quote = char;
    else if (char === "{") depth++;
    else if (char === "}" && --depth === 0) return at;
  }
  return text.length;
}

const declarationsOf = (body: string) => statements(body).flatMap(item => "name" in item ? [[item.name, item.value] as [string, string]] : []);

function splitSelectors(prelude: string): string[] {
  const out: string[] = [];
  let depth = 0, start = 0, quote = "";
  for (let index = 0; index < prelude.length; index++) {
    const char = prelude[index]!;
    if (char === "\\") { index++; continue; }
    if (quote) { if (char === quote) quote = ""; continue; }
    if (char === '"' || char === "'") quote = char;
    else if (char === "(" || char === "[") depth++;
    else if (char === ")" || char === "]") depth--;
    else if (char === "," && depth === 0) { out.push(prelude.slice(start, index).trim()); start = index + 1; }
  }
  out.push(prelude.slice(start).trim());
  return out.filter(Boolean);
}

/** Where `&` stands in a selector, outside strings and attribute values. */
function nestingAt(selector: string): number[] {
  const out: number[] = [];
  let quote = "", bracket = false;
  for (let index = 0; index < selector.length; index++) {
    const char = selector[index]!;
    if (char === "\\") { index++; continue; }
    if (quote) { if (char === quote) quote = ""; continue; }
    if (char === '"' || char === "'") quote = char;
    else if (char === "[") bracket = true;
    else if (char === "]") bracket = false;
    else if (char === "&" && !bracket) out.push(index);
  }
  return out;
}

/** A nested rule's selector under each of its parent rule's: `&` is the parent, a descendant when absent. */
function nest(selector: string, parents: readonly Parent[]): Parent[] {
  const places = nestingAt(selector);
  const specificities = parents.map(({ text, raise }) => {
    try { return parseSelectorList(text)[0]!.specificity + raise; } catch { return 0; }
  });
  const highest = Math.max(...specificities), uses = places.length || 1;
  // `& + &` of a list pairs any two of it.
  const each = places.length > 1 && parents.length > 1 ? [{ text: ":is(" + parents.map(({ text }) => text).join(", ") + ")", raise: 0 }] : parents;
  return each.map(({ text: parent, raise }, index) => {
    const complex = /[\s>+~]/.test(parent.replace(/\([^()]*(?:\([^()]*\)[^()]*)*\)|\[[^\]]*\]/g, ""));
    let out = "", from = 0;
    for (const at of places) {
      const leads = at === 0 || /[\s>+~(,]/.test(selector[at - 1]!);
      const whole = /[-\w]/.test(selector[at + 1] ?? "") || (at > 0 && complex) || (!leads && /^[a-z*]/i.test(parent));
      out += selector.slice(from, at) + (whole ? ":is(" + parent + ")" : parent);
      from = at + 1;
    }
    out += selector.slice(from);
    return {
      text: places.length && !/^[>+~]/.test(selector) ? out : parent + " " + out,
      raise: each === parents ? uses * (highest - specificities[index]! + raise) : 0,
    };
  });
}

/** Whether an `@supports` condition holds: a declaration a Tarve style has a form for, a selector it can match. */
function supports(condition: string): boolean {
  return parseCondition(condition.replace(/\s+/g, " ").trim(), text => {
    const selector = /^selector\((.+)\)$/.exec(text)?.[1];
    if (selector) {
      try { parseSelectorList(selector); return true; } catch { return false; }
    }
    const declaration = /^([\w-]+)\s*:\s*(.+)$/.exec(text);
    if (!declaration) return undefined;
    const name = declaration[1]!.toLowerCase(), value = declaration[2]!.replace(/\s*!\s*important$/i, "");
    if (name.startsWith("--")) return true;
    if (checkDeclaration(name, value) === false) return false;
    const { inline, ...style } = cssStyle([[name, value]]);
    return inline !== undefined || acceptsStyle(style);
  }) === true;
}

/** A rule's selector, and what `&` standing for a whole list adds to its specificity. */
interface Parent { text: string; raise: number }
interface Scope { media: string[]; layer?: string; parents?: readonly Parent[]; /** Directly in `@scope`. */ scoped?: boolean }

/**
 * Parses Svelte's emitted CSS into rules (at build time); `warn` hears about what Tarve cannot match.
 * `sheet` tells the unnamed layers of sheets registered together apart.
 */
export function parseCss(code: string, warn?: (message: string) => void, sheet = ""): CssRule[] {
  const rules: CssRule[] = [];
  let anonymous = 0;
  const within = (scope: Scope) => ({ ...(scope.media.length ? { media: scope.media } : {}), ...(scope.layer ? { layer: scope.layer } : {}) });

  const style = (declarations: Declaration[], scope: Scope) => {
    if (!declarations.length) return;
    // Values with `var()` are known only as an element renders, which drops the bad ones without a word.
    if (warn) for (const { name, value } of declarations) {
      if (!value.includes("var(") && checkDeclaration(name, value) === false) warn(scope.parents!.map(({ text }) => text).join(", ") + " { " + name + ": " + value + " } is not supported");
    }
    const read = scope.parents!.filter(({ text }) => {
      try { parseSelectorList(text); return true; } catch (error) {
        warn?.('selector "' + text + '": ' + (error as Error).message);
        return false;
      }
    });
    for (const important of [false, true]) {
      const list = declarations.filter(item => item.important === important).map(item => [item.name, item.value] as [string, string]);
      if (list.length) for (const { text, raise } of read) rules.push({ selector: text, declarations: list, ...within(scope), ...(raise ? { raise } : {}), ...(important ? { important } : {}) });
    }
  };

  const at = (prelude: string, body: string | undefined, scope: Scope) => {
    const [, name, argument] = /^@([\w-]+)\s*([\s\S]*)$/.exec(prelude) ?? [];
    if (name === "layer") {
      const path = (layer: string) => scope.layer ? scope.layer + "." + layer : layer;
      const names = argument!.split(",").map(layer => layer.trim()).filter(Boolean);
      if (body === undefined) rules.push({ selector: "", declarations: [], layers: names.map(path) });
      else visit(body, { ...scope, layer: path(names[0] ?? "(" + sheet + anonymous++ + ")") });
      return;
    }
    if (body === undefined) {
      if (!TAILWIND_DIRECTIVE.test(prelude) && name !== "import" && name !== "namespace") warn?.(prelude + " is not supported");
      return;
    }
    switch (name) {
      case "theme": rules.push({ selector: "", declarations: [], theme: declarationsOf(body) }); return;
      case "media": {
        const media = parseMedia(argument!);
        if (!media.known) warn?.("@media " + argument + " is not supported");
        if (media.holds !== false) visit(body, media.holds === true ? scope : { ...scope, media: [...scope.media, argument!] });
        return;
      }
      case "supports": if (supports(argument!)) visit(body, scope); return;
      case "scope": {
        const root = /^\(([\s\S]+)\)$/.exec(argument!)?.[1];
        if (!root || /\)\s*to\s*\(/.test(argument!)) break;
        visit(body, { ...scope, scoped: true, parents: [{ text: ":where(" + root.trim() + ")", raise: 0 }] });
        return;
      }
      case "property": {
        const declarations = declarationsOf(body);
        const initial = declarations.find(([key]) => key === "initial-value")?.[1];
        if (initial !== undefined) rules.push({ selector: "", declarations: [], initial: { name: argument!.trim(), value: initial, inherits: declarations.find(([key]) => key === "inherits")?.[1] !== "false" } });
        return;
      }
      case "keyframes": case "-webkit-keyframes": {
        const frames: { offset: number; declarations: [string, string][] }[] = [];
        for (const item of statements(body)) {
          if ("name" in item || item.body === undefined) continue;
          for (const stop of item.prelude.split(",")) {
            const text = stop.trim().toLowerCase();
            const offset = text === "from" ? 0 : text === "to" ? 1 : parseFloat(text) / 100;
            if (Number.isFinite(offset)) frames.push({ offset, declarations: declarationsOf(item.body) });
          }
        }
        rules.push({ selector: "", declarations: [], keyframes: { name: argument!.trim().replace(/^(["'])(.*)\1$/, "$2"), frames: frames.sort((a, b) => a.offset - b.offset) } });
        return;
      }
      case "font-face": return;
    }
    warn?.(prelude + " is not supported");
  };

  const visit = (text: string, scope: Scope) => {
    let run: Declaration[] = [];
    // Declarations after a nested rule come after it in the cascade.
    const settle = () => { if (scope.parents) style(run, scope); run = []; };
    for (const item of statements(text)) {
      if ("name" in item) { run.push(item); continue; }
      settle();
      if (item.prelude[0] === "@") at(item.prelude, item.body, scope);
      else {
        const selectors = splitSelectors(item.prelude);
        const parents = scope.parents ? selectors.flatMap(selector => {
          // `:scope` is the scope's root, a class's worth of specificity where `&` has none.
          const own = scope.scoped ? selector.split(/:scope(?![\w-])/) : [selector];
          return nest(own.join("&"), scope.parents!).map(({ text, raise }) => ({ text, raise: raise + (own.length - 1) * 10 }));
        }) : selectors.map(text => ({ text, raise: 0 }));
        visit(item.body!, { ...scope, scoped: false, parents });
      }
    }
    settle();
  };

  // Comments go first, but not what looks like one inside a string (`@source "./**/*.svelte"`).
  const text = code.replace(COMMENTS, (_, string: string | undefined) => string ?? "");
  if (/@import\s+(?:url\()?["']tailwindcss["'/]/.test(text)) rules.push({ selector: "", declarations: [], tailwind: true });
  visit(text, { media: [] });
  return rules;
}

/** An `@import`: its target, and `css` put under the layer and conditions it names. */
export interface CssImport { url: string; conditional: boolean; wrap(css: string): string }

/** The `@import`s of a style sheet that are files (not Tailwind's own `@import "tailwindcss"`). */
export function cssImports(code: string): CssImport[] {
  const out: CssImport[] = [];
  for (const [, quoted, bare, rest] of code.replace(COMMENTS, (_, string: string | undefined) => string ?? "").matchAll(/@import\s+(?:url\(\s*)?(?:["']([^"']+)["']|([^"'\s;)]+))\s*\)?\s*([^;]*)/g)) {
    const url = quoted ?? bare!;
    if (/^tailwindcss(\/|$)/.test(url)) continue;
    const layer = /^layer(?:\(([^)]*)\))?(?![\w-])/.exec(rest!);
    const after = layer ? rest!.slice(layer[0].length).trim() : rest!.trim();
    const supported = /^supports\(((?:[^()]|\([^()]*\))*)\)/.exec(after);
    const media = (supported ? after.slice(supported[0].length) : after).trim();
    const heads = [layer && "@layer " + (layer[1] ?? "(" + url.replace(/[^\w-]+/g, "-") + ")"), supported && "@supports " + (supported[1]!.trim()[0] === "(" ? supported[1] : "(" + supported[1] + ")"), media && "@media " + media].filter(Boolean);
    out.push({ url, conditional: heads.length > 0, wrap: css => heads.join(" { ") + (heads.length ? " { " : "") + css + " }".repeat(heads.length) });
  }
  return out;
}
