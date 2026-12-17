import { currentRenderScope } from "./render-scope";

/**
 * Whether the default locale lowercases I to ı (Turkish, Azerbaijani): every other one lowercases
 * as `toLowerCase` does once the marks are gone (Lithuanian only adds dots above).
 */
let turkic: boolean | undefined;
const defaultTurkic = () => turkic ??= "I".toLocaleLowerCase() !== "i";
/** Code points with the marks of their canonical decomposition removed, as folding meets them. */
const unmarked = new Map<number, string>();

/** `code` with the marks of its canonical decomposition removed, and final ς as σ. */
function unmark(code: number): string {
  let text = unmarked.get(code);
  if (text === undefined) {
    unmarked.set(code, text = code === 0x3c2 ? "σ" : String.fromCodePoint(code).normalize("NFD").replace(/\p{M}/gu, ""));
  }
  return text;
}

/**
 * A name as type-ahead compares it: lower case in `locale` (the default one when undefined), its
 * final ς as σ, without diacritics ("Émile" and "emile" are the same): `normalize("NFD")` less
 * the marks, then `normalize("NFC")`, one code point at a time, which is the same.
 * scripts/generate-typeahead-fold.ts makes the Go host's table from it.
 */
export function foldName(text: string, locale?: string): string {
  const lower = locale !== undefined || defaultTurkic() ? text.toLocaleLowerCase(locale) : text.toLowerCase();
  let folded = "";
  let plain = 0;
  for (let index = 0; index < lower.length; index++) {
    if (lower.charCodeAt(index) < 0x80) continue;
    const code = lower.codePointAt(index)!;
    folded += lower.slice(plain, index) + unmark(code);
    if (code > 0xffff) index++;
    plain = index + 1;
  }
  return plain === 0 ? lower : (folded + lower.slice(plain)).normalize("NFC");
}

/** `typeAheadMatch` over whether the name of an item starts with a folded string (`foldName`). */
export function typeAheadFind(query: string, count: number, starts: (index: number, needle: string) => boolean, from = -1): number {
  const folded = foldName(query);
  if (folded === "" || count <= 0) return -1;
  const first = folded.codePointAt(0)!;
  const initial = String.fromCodePoint(first);
  const repeated = [...folded].every(char => char === initial);
  const needle = repeated ? initial : folded;
  const start = from < 0 || from >= count ? 0 : repeated ? from + 1 : from;
  for (let step = 0; step < count; step++) {
    const index = (start + step) % count;
    if (starts(index, needle)) return index;
  }
  return -1;
}

/**
 * The item a type-ahead string names (WAI-ARIA APG), of `count` items whose names `label` gives
 * (`undefined`: an item focus cannot reach, a disabled one): the next one from `from` (the
 * item with focus or the value, -1 for none) whose name starts with `query`, ignoring case and
 * diacritics, wrapping past the end. A string of one character, or of one character over and
 * over, starts after `from` and so cycles through the items with that initial; a longer one
 * starts at `from`, so the item it named stays while it still names it. -1 when none does.
 */
export function typeAheadMatch(query: string, count: number, label: (index: number) => string | undefined, from = -1): number {
  return typeAheadFind(query, count, (index, needle) => {
    const name = label(index);
    return name !== undefined && (startsAlone(name, needle) ?? foldName(name).startsWith(needle));
  }, from);
}

/** Code points below U+1100 folded alone. */
const pieces = new Map<number, string>();

/**
 * Whether `text` folded (`foldName`, the default locale) starts with the folded `needle`, told
 * one code point at a time while those it begins with are below U+1100: each folds alone as it
 * does in the name. Undefined past those (some compose with the next one, as Hangul jamo do) and
 * at an I a Turkic locale lowercases its own way.
 */
function startsAlone(text: string, needle: string): boolean | undefined {
  let at = 0;
  for (let index = 0; at < needle.length; index++) {
    if (index >= text.length) return false;
    let code = text.charCodeAt(index);
    if (code < 0x80) {
      if (code === 0x49 && defaultTurkic()) return undefined;
      if (code >= 0x41 && code <= 0x5a) code += 0x20;
      if (code !== needle.charCodeAt(at++)) return false;
      continue;
    }
    if (code >= 0x1100) return undefined;
    let piece = pieces.get(code);
    if (piece === undefined) {
      piece = "";
      for (const char of String.fromCharCode(code).toLowerCase()) piece += unmark(char.codePointAt(0)!);
      pieces.set(code, piece);
    }
    for (let char = 0; char < piece.length && at < needle.length; char++) {
      if (piece.charCodeAt(char) !== needle.charCodeAt(at++)) return false;
    }
  }
  return true;
}

interface NameCache {
  tag: unknown;
  /** The render scope (window) it was made in: tags are unique only inside one. */
  scope: object;
  /** By index: the item's name once read, null for none, its fold once a search needed it. */
  names: (string | null | undefined)[];
  /** By index: 1 when `names` holds the fold. */
  folded: Uint8Array;
}

const nameCaches = new WeakMap<readonly unknown[], NameCache>();

/**
 * Whether the name of an item of `source` starts with a folded string (`typeAheadFind`), its
 * names given by `label` by index (`undefined`: none). Each is read when a search first reaches
 * it, and folded when its start does not fold one character at a time, then kept for later keys
 * while `source` (a new array when its items change) and `tag` (what else the names depend on)
 * stay.
 */
export function typeAheadNames(source: readonly unknown[], tag: unknown, label: (index: number) => string | undefined): (index: number, needle: string) => boolean {
  let cache: NameCache | undefined;
  const scope = currentRenderScope();
  return (index, needle) => {
    if (!cache) {
      cache = nameCaches.get(source);
      if (!cache || cache.tag !== tag || cache.scope !== scope || cache.names.length !== source.length) {
        nameCaches.set(source, cache = { tag, scope, names: new Array(source.length).fill(undefined), folded: new Uint8Array(source.length) });
      }
    }
    let text = cache.names[index];
    if (text === undefined) text = cache.names[index] = label(index) ?? null;
    if (text === null) return false;
    if (cache.folded[index]) return text.startsWith(needle);
    const alone = startsAlone(text, needle);
    if (alone !== undefined) return alone;
    cache.folded[index] = 1;
    return (cache.names[index] = foldName(text)).startsWith(needle);
  };
}
