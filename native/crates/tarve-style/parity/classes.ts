/**
 * The class strings of packages/core/src/tailwind.test.tsx and tailwind-parity.test.tsx, read from
 * the test files themselves so the parity test follows them: every `tw("…")` and `class="…"` of
 * the first, and the `CLASSES`, `COMPOSITES` and `SHADOW_COMPOSITES` tables of the second.
 */
import { readFileSync } from "node:fs";

const source = (name: string) => readFileSync(new URL(`../../../../packages/core/src/${name}`, import.meta.url), "utf8");

const strings = (text: string) => [...text.matchAll(/"((?:[^"\\]|\\.)*)"/g)].map(match => match[1]!);

/** The text of `const NAME… = [ … ];` in `text`. */
function table(text: string, name: string): string {
  const start = text.indexOf(`const ${name}`);
  if (start < 0) throw new Error(`no ${name} in tailwind-parity.test.tsx`);
  const open = text.indexOf("[", text.indexOf("=", start));
  const close = text.indexOf("\n];", open);
  return text.slice(open + 1, close);
}

const unit = source("tailwind.test.tsx");
const parity = source("tailwind-parity.test.tsx");
const found = [
  ...[...unit.matchAll(/\btw\("((?:[^"\\]|\\.)*)"/g)].map(match => match[1]!),
  ...[...unit.matchAll(/\bclass(?:Name)?="([^"]*)"/g)].map(match => match[1]!),
  ...strings(table(parity, "CLASSES")),
  ...[...table(parity, "COMPOSITES").matchAll(/\[([^\]]*)\]/g)].map(match => strings(match[1]!).join(" ")),
  ...[...table(parity, "SHADOW_COMPOSITES").matchAll(/\[([^\]]*)\]/g)].map(match => strings(match[1]!).join(" ")),
];

/** Logical classes among physical ones, and in variants: the cascade `LogicalCascade` settles. */
const LOGICAL = [
  "ps-4 pl-2", "pl-2 ps-4", "rtl:ps-4 p-2", "ms-2 mx-4", "mx-4 ms-2", "border-s-2 border-l-4", "border-s-red-500 border-red-500",
  "rounded-ss-lg rounded-l-sm", "rounded-l-sm rounded-ss-lg", "hover:ps-4 hover:pl-1", "md:ps-4 pl-2", "md:ps-4 md:pl-2", "start-2 left-0",
  "ltr:pe-3 pr-1", "p-2 first:pt-0 last:pb-0 odd:bg-muted md:p-4 lg:p-6", "portrait:p-1 landscape:p-3", "rtl:text-right ltr:text-left",
  "pointer-coarse:p-6 pointer-fine:p-2 motion-reduce:opacity-50 motion-safe:opacity-100", "contrast-more:border-2 forced-colors:border-4 not-forced-colors:border-0",
  "dark:md:p-8 dark:p-2 md:p-4", "rounded-lg first:rounded-t-none", "border-2 last:border-b-0",
];

export const CLASS_CASES: [id: string, classes: string][] = [...new Set([...found, ...LOGICAL])].map(classes => [classes || "(empty)", classes]);
export const FOLD_CASES: string[] = CLASS_CASES.map(([, classes]) => classes)
  .filter(classes => /(^|\s)(-?\w+:)*(dark|rtl|ltr|first|last|odd|even|sm|md|lg|xl|2xl|portrait|landscape|pointer-\w+|motion-\w+|contrast-more|forced-colors|not-forced-colors):|(^|[\s:])-?(ps|pe|ms|me|start|end|border-[se]|rounded-(s|e|ss|se|es|ee))(-|\s|$)/.test(classes));
