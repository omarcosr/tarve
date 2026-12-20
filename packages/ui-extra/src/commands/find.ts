import { findRanges, store, type ViewProps } from "@tarve/core";

/** A text node's `highlight` prop. */
export type TextHighlight = NonNullable<ViewProps["highlight"]>;

/** What the find bar searches for. */
export interface FindQuery {
  text: string;
  caseSensitive: boolean;
  wholeWord: boolean;
  /** `text` is a JavaScript regular expression (Unicode mode). */
  regex: boolean;
}

/** Where a search stands: how many matches, which one is current (-1 for none), and why it failed. */
export interface FindStatus {
  count: number;
  active?: number;
  /** An invalid regular expression, a search the host could not run. */
  error?: string;
}

/**
 * The host side of a find bar: a text view, a list, a document model. `find` runs the search
 * (sync or async; the bar keeps only the newest answer), `select` makes a match current and
 * shows it, `replace`/`replaceAll` (optional: without them the bar has no replace row) change
 * the content and answer the search's new status.
 */
export interface FindProvider {
  find(query: FindQuery): FindStatus | Promise<FindStatus>;
  select(index: number, query: FindQuery): void;
  replace?(index: number, replacement: string, query: FindQuery): FindStatus | Promise<FindStatus>;
  replaceAll?(replacement: string, query: FindQuery): FindStatus | Promise<FindStatus>;
  /** The bar closed or its query emptied: drop the highlights. */
  clear?(): void;
}

/** A match: UTF-16 offsets, as `highlight` ranges take them. */
export interface FindMatch {
  start: number;
  end: number;
}

const MAX_MATCHES = 50_000;
const WORD = /[\p{Alphabetic}\p{Number}_]/u;

function wordAt(text: string, offset: number): boolean {
  const point = text.codePointAt(offset);
  return point !== undefined && WORD.test(String.fromCodePoint(point));
}

function wordBefore(text: string, offset: number): boolean {
  if (offset === 0) return false;
  const last = text.charCodeAt(offset - 1);
  return wordAt(text, last >= 0xdc00 && last <= 0xdfff ? offset - 2 : offset - 1);
}

function expression(query: FindQuery, sticky = false): RegExp {
  return new RegExp(query.text, `${sticky ? "y" : "g"}u${query.caseSensitive ? "" : "i"}`);
}

/** The regular expression matches of `query` in `text`, empty ones left out (they would never end). */
function regexMatches(text: string, query: FindQuery): RegExpExecArray[] {
  const pattern = expression(query);
  const out: RegExpExecArray[] = [];
  for (let found = pattern.exec(text); found && out.length < MAX_MATCHES; found = pattern.exec(text)) {
    if (found[0].length === 0) {
      pattern.lastIndex = found.index + (text.codePointAt(found.index)! > 0xffff ? 2 : 1);
      continue;
    }
    const end = found.index + found[0].length;
    if (query.wholeWord && (wordBefore(text, found.index) || wordAt(text, end))) continue;
    out.push(found);
  }
  return out;
}

/** The matches of `query` in `text`, or the error of an invalid regular expression. */
export function findMatches(text: string, query: FindQuery): { matches: FindMatch[]; error?: string } {
  if (!query.text) return { matches: [] };
  if (!query.regex) return { matches: findRanges({ text, query: query.text, caseSensitive: query.caseSensitive, wholeWord: query.wholeWord }) };
  try {
    return { matches: regexMatches(text, query).map(found => ({ start: found.index, end: found.index + found[0].length })) };
  } catch (error) {
    return { matches: [], error: error instanceof SyntaxError ? "Invalid regular expression" : String(error) };
  }
}

/** `replacement` for a regular expression match, as `String.prototype.replace` expands `$&`, `$1`, `$<name>`, `` $` ``, `$'` and `$$`. */
function expand(replacement: string, found: RegExpExecArray, text: string): string {
  const groups = found.length - 1;
  return replacement.replace(/\$(\$|&|`|'|(\d\d?)|<([^>]*)>)/g, (whole: string, token: string, digits?: string, name?: string) => {
    if (token === "$") return "$";
    if (token === "&") return found[0];
    if (token === "`") return text.slice(0, found.index);
    if (token === "'") return text.slice(found.index + found[0].length);
    if (name !== undefined) return found.groups ? found.groups[name] ?? "" : whole;
    let number = Number(digits);
    let rest = "";
    if (number > groups && digits!.length === 2) {
      number = Number(digits![0]);
      rest = digits![1]!;
    }
    if (number < 1 || number > groups) return whole;
    return (found[number] ?? "") + rest;
  });
}

/** `text` with matches `which` (all when undefined) of `query` replaced. */
export function replaceMatches(text: string, query: FindQuery, replacement: string, which?: number): { text: string; replaced: number } {
  const literal = !query.regex;
  const found = literal ? undefined : regexMatches(text, query);
  const ranges = found ? found.map(each => ({ start: each.index, end: each.index + each[0].length })) : findMatches(text, query).matches;
  const pick = which === undefined ? ranges.map((_, index) => index) : which >= 0 && which < ranges.length ? [which] : [];
  let out = "";
  let last = 0;
  for (const index of pick) {
    const range = ranges[index]!;
    out += text.slice(last, range.start) + (found ? expand(replacement, found[index]!, text) : replacement);
    last = range.end;
  }
  return { text: out + text.slice(last), replaced: pick.length };
}

/** What a highlight paints: a text node's `highlight` prop. */
export interface FindHighlightColors {
  color?: string;
  activeColor?: string;
}

export interface TextFindProviderOptions {
  /** The text searched, read on every search. */
  text: () => string;
  /** Replacing writes the new text here; without it the find bar has no replace row. */
  setText?: (text: string) => void;
  /** A match became the current one: scroll it into view, select it. */
  onSelect?: (match: FindMatch, index: number) => void;
}

export interface TextFindProvider extends FindProvider {
  readonly matches: readonly FindMatch[];
  readonly active: number;
  /** The `highlight` prop of the text node showing it (`Text`, `TextArea`, `Code`…); views reading it render again as it changes. */
  highlight(colors?: FindHighlightColors): TextHighlight | undefined;
}

/** A find provider over one text: searches it in JavaScript and highlights the matches through `highlight()`. */
export function createTextFindProvider(options: TextFindProviderOptions): TextFindProvider {
  let matches: FindMatch[] = [];
  let active = -1;
  const changes = store({ version: 0 });
  const update = (next: FindMatch[], current: number) => {
    matches = next;
    active = next.length === 0 ? -1 : Math.min(Math.max(current, 0), next.length - 1);
    changes.version++;
  };
  const search = (query: FindQuery, current: number): FindStatus => {
    const { matches: found, error } = findMatches(options.text(), query);
    update(found, current);
    return { count: found.length, active, ...(error ? { error } : {}) };
  };
  const provider: TextFindProvider = {
    get matches() { return matches; },
    get active() { return active; },
    find: query => search(query, active),
    select(index) {
      if (index < 0 || index >= matches.length) return;
      active = index;
      changes.version++;
      options.onSelect?.(matches[index]!, index);
    },
    clear() { update([], -1); },
    highlight(colors) {
      void changes.version;
      if (matches.length === 0) return undefined;
      return { ranges: matches, activeIndex: active, ...colors };
    },
  };
  if (options.setText) {
    const setText = options.setText;
    provider.replace = (index, replacement, query) => {
      setText(replaceMatches(options.text(), query, replacement, index).text);
      return search(query, index);
    };
    provider.replaceAll = (replacement, query) => {
      setText(replaceMatches(options.text(), query, replacement).text);
      return search(query, 0);
    };
  }
  return provider;
}

/** A match in a list: the item's index and the offsets in its text. */
export interface ListFindMatch extends FindMatch {
  item: number;
}

export interface ListFindProviderOptions {
  count: () => number;
  /** An item's searchable text. */
  text: (item: number) => string;
  /** Replacing writes an item's new text here; without it the find bar has no replace row. */
  setText?: (item: number, text: string) => void;
  /** A match became the current one: scroll its item into view (`app.scrollToItem`), select it. */
  onSelect?: (match: ListFindMatch, index: number) => void;
}

export interface ListFindProvider extends FindProvider {
  readonly matches: readonly ListFindMatch[];
  readonly active: number;
  /** The `highlight` prop of item `item`'s text: its matches, the current one marked. */
  highlightFor(item: number, colors?: FindHighlightColors): TextHighlight | undefined;
}

/** A find provider over a list's items (a `VirtualList`, a `GridView`): matches in item order. */
export function createListFindProvider(options: ListFindProviderOptions): ListFindProvider {
  let matches: ListFindMatch[] = [];
  let active = -1;
  const changes = store({ version: 0 });
  const search = (query: FindQuery, current: number): FindStatus => {
    const found: ListFindMatch[] = [];
    let error: string | undefined;
    const total = options.count();
    for (let item = 0; item < total && found.length < MAX_MATCHES && error === undefined; item++) {
      const result = findMatches(options.text(item), query);
      error = result.error;
      for (const match of result.matches) found.push({ item, start: match.start, end: match.end });
    }
    matches = found;
    active = found.length === 0 ? -1 : Math.min(Math.max(current, 0), found.length - 1);
    changes.version++;
    return { count: found.length, active, ...(error ? { error } : {}) };
  };
  /** The first match of `item` (matches are in item order). */
  const firstOf = (item: number) => {
    let low = 0, high = matches.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if (matches[middle]!.item < item) low = middle + 1;
      else high = middle;
    }
    return low;
  };
  const provider: ListFindProvider = {
    get matches() { return matches; },
    get active() { return active; },
    find: query => search(query, active),
    select(index) {
      if (index < 0 || index >= matches.length) return;
      active = index;
      changes.version++;
      options.onSelect?.(matches[index]!, index);
    },
    clear() {
      matches = [];
      active = -1;
      changes.version++;
    },
    highlightFor(item, colors) {
      void changes.version;
      const from = firstOf(item);
      let to = from;
      while (to < matches.length && matches[to]!.item === item) to++;
      if (to === from) return undefined;
      const ranges = matches.slice(from, to).map(({ start, end }) => ({ start, end }));
      return { ranges, ...(active >= from && active < to ? { activeIndex: active - from } : {}), ...colors };
    },
  };
  if (options.setText) {
    const setText = options.setText;
    const replaceIn = (query: FindQuery, replacement: string, only?: number) => {
      const items = only === undefined ? [...new Set(matches.map(match => match.item))] : [matches[only]?.item].filter((item): item is number => item !== undefined);
      for (const item of items) {
        const which = only === undefined ? undefined : only - firstOf(item);
        setText(item, replaceMatches(options.text(item), query, replacement, which).text);
      }
    };
    provider.replace = (index, replacement, query) => {
      replaceIn(query, replacement, index);
      return search(query, index);
    };
    provider.replaceAll = (replacement, query) => {
      replaceIn(query, replacement);
      return search(query, 0);
    };
  }
  return provider;
}
