// What a locale writes numbers and times with, read from what Intl formats (the same on Bun,
// Node.js and txiki.js, whose Intl formats from the same ICU data), not from formatToParts or
// resolvedOptions, which txiki.js's Intl does not fill.

import { roundTo } from "./shared";

/** Bidi marks some locales put around signs and periods. */
const MARKS = /[\u200e\u200f\u061c]/g;

export interface NumberSymbols {
  /** The locale's digits 0–9 (Arabic-Indic, Devanagari… or ASCII). */
  digits: string[];
  decimal: string;
  /** Empty when the locale groups with none. */
  group: string;
  /** Digits in the group before the decimal separator, and in the ones before it (3 and 3; 3 and 2 in India). */
  grouping: [last: number, others: number];
  minus: string;
}

const symbols = new Map<string, NumberSymbols>();

export function numberSymbols(locale?: string): NumberSymbols {
  const key = locale ?? "";
  let found = symbols.get(key);
  if (found) return found;
  const plain = new Intl.NumberFormat(locale, { useGrouping: false, maximumFractionDigits: 1 });
  const digits = Array.from({ length: 10 }, (_, digit) => plain.format(digit).replace(MARKS, ""));
  const strip = (text: string) => [...text.replace(MARKS, "")].filter(char => !digits.includes(char)).join("");
  const grouped = new Intl.NumberFormat(locale, { useGrouping: true }).format(1_234_567_890).replace(MARKS, "");
  const group = [...strip(grouped)][0] ?? "";
  const sizes = group ? grouped.split(group).map(part => [...part].length) : [];
  found = {
    digits,
    decimal: strip(plain.format(1.5)) || ".",
    group,
    grouping: [sizes.at(-1) ?? 3, sizes.length > 2 ? sizes.at(-2)! : sizes.at(-1) ?? 3],
    minus: strip(plain.format(-1)) || "-",
  };
  symbols.set(key, found);
  return found;
}

/** Characters that stand for the group separator when the locale's is a space: people type a plain one. */
const SPACE = /[\s\u00a0\u202f\u2009]/;

/**
 * The number `text` writes in `locale` (its digits, decimal and group separators and minus sign;
 * ASCII digits and `-`/`+` too), or undefined when it writes none. Group separators must group as
 * the locale does: "1.5" is no number in German (where "." groups thousands), nor "1,5" in English.
 */
export function parseLocaleNumber(text: string, locale?: string): number | undefined {
  const { digits, decimal, group, grouping: [last, others], minus } = numberSymbols(locale);
  let plain = "";
  // The digits of each group of the whole part, when separators split it.
  const groups = [0];
  let fraction = false;
  for (const char of text.replace(MARKS, "").trim()) {
    const digit = digits.indexOf(char);
    const isDigit = digit >= 0 || (char >= "0" && char <= "9");
    if (digit >= 0) plain += String(digit);
    else if (char === decimal) { plain += "."; fraction = true; }
    else if (char === group || (group.trim() === "" && SPACE.test(char))) {
      if (fraction) return undefined;
      groups.push(0);
      continue;
    } else if (char === minus || char === "-" || char === "\u2212") plain += "-";
    else plain += char;
    if (isDigit && !fraction) groups[groups.length - 1]! += 1;
  }
  if (groups.length > 1) {
    const [first, ...rest] = groups;
    const end = rest.pop()!;
    if (end !== last || rest.some(size => size !== others) || first! < 1 || first! > others) return undefined;
  }
  if (!/^[+-]?(?:\d+\.?\d*|\.\d+)$/.test(plain)) return undefined;
  return Number(plain);
}

const numberFormats = new Map<string, Intl.NumberFormat>();

/** `value` as `locale` writes it, with exactly `precision` decimals; what rounds to zero has no minus sign. */
export function formatLocaleNumber(value: number, locale: string | undefined, precision: number, useGrouping = true): string {
  const key = `${locale ?? ""}|${precision}|${useGrouping}`;
  let format = numberFormats.get(key);
  if (!format) numberFormats.set(key, format = new Intl.NumberFormat(locale, { minimumFractionDigits: precision, maximumFractionDigits: precision, useGrouping }));
  return format.format(roundTo(value, precision));
}

/** The locale's digits in `text` as ASCII. */
export function asciiDigits(text: string, locale?: string): string {
  const { digits } = numberSymbols(locale);
  return [...text].map(char => {
    const digit = digits.indexOf(char);
    return digit >= 0 ? String(digit) : char;
  }).join("");
}

export type HourCycle = "h12" | "h23";

const hourCycles = new Map<string, HourCycle>();

/** Whether `locale` writes times on a 12-hour clock (`h12`) or a 24-hour one (`h23`). */
export function localeHourCycle(locale?: string): HourCycle {
  const key = locale ?? "";
  let found = hourCycles.get(key);
  if (found) return found;
  const text = new Intl.DateTimeFormat(locale, { hour: "numeric", minute: "2-digit" }).format(new Date(2000, 0, 1, 13, 5));
  hourCycles.set(key, found = asciiDigits(text, locale).includes("13") ? "h23" : "h12");
  return found;
}

const periods = new Map<string, [string, string]>();

/** The names `locale` gives the morning and the afternoon on a 12-hour clock ("AM", "PM"). */
export function dayPeriods(locale?: string): [string, string] {
  const key = locale ?? "";
  const found = periods.get(key);
  if (found) return [...found];
  const format = new Intl.DateTimeFormat(locale, { hour: "numeric", minute: "2-digit", hour12: true });
  const name = (hour: number) => asciiDigits(format.format(new Date(2000, 0, 1, hour, 5)), locale)
    .replace(MARKS, "").replace(/[0-9]/g, "").replace(/[:.\s\u00a0\u202f]+/g, " ").trim();
  const names: [string, string] = [name(1), name(13)];
  periods.set(key, names);
  return [...names];
}

const dateFormats = new Map<string, Intl.DateTimeFormat>();

/** A `YYYY-MM-DD` date as `locale` writes it ("Mar 5, 2024"). */
export function formatLocaleDate(date: string, locale?: string): string {
  const key = locale ?? "";
  let format = dateFormats.get(key);
  if (!format) dateFormats.set(key, format = new Intl.DateTimeFormat(locale, { month: "short", day: "numeric", year: "numeric" }));
  const [year, month, day] = date.split("-").map(Number) as [number, number, number];
  return format.format(new Date(year, month - 1, day));
}
