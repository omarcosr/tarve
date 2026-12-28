// The reactive check's cases (rust/parity/generated/reactive) on TSX: which ones TSX itself follows.
// A case mounts with its props bound to a phase signal at its first phase, then sets each next
// phase and renders, and must equal a fresh mount at that phase each time (A, B and back to A for
// one prop). A case TSX does not follow is a prop TSX ignores after mount (defaultValue,
// autoFocus, …): tests/reactive.rs exempts it.
//   bun rust/parity/reactive.tsx [--out rust/parity/out/reactive-ts.json] [--fixtures Button,div] [--filter <text>] [--matrix]
// Writes { version, cases: { [name]: { follows: true } | { follows: false, why } | { error } } }.
// `--matrix`: the style and class matrix's cases (generated/matrix/reactive) instead.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { signal } from "@tarve/core";
import { Headless } from "./lib/headless";
import { ensureDir, PARITY } from "./lib/project";
import type { ReactiveCase } from "./lib/scenario";

const args = process.argv.slice(2);
const { cases } = (await import(args.includes("--matrix") ? "./generated/matrix/reactive/index" : "./generated/reactive/index")) as { cases: ReactiveCase[] };
const option = (name: string) => { const at = args.indexOf(name); return at >= 0 ? args[at + 1] : undefined; };
const out = option("--out") ?? join(PARITY, "out", "reactive-ts.json");
const filter = option("--filter");
const fixtures = option("--fixtures")?.split(",").map(name => name.trim());

/** The first place two TSX documents differ (their ids are tree paths: equal for one view). */
function difference(want: unknown, got: unknown, path = ""): string | undefined {
  if (Object.is(want, got)) return undefined;
  if (Array.isArray(want) && Array.isArray(got)) {
    for (let i = 0; i < Math.min(want.length, got.length); i++) {
      const found = difference(want[i], got[i], `${path}[${i}]`);
      if (found) return found;
    }
    return want.length === got.length ? undefined : `${path}: ${want.length} items != ${got.length}`;
  }
  if (want && got && typeof want === "object" && typeof got === "object" && !Array.isArray(want) && !Array.isArray(got)) {
    const a = want as Record<string, unknown>, b = got as Record<string, unknown>;
    for (const key of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const found = difference(a[key], b[key], path ? `${path}.${key}` : key);
      if (found) return found;
    }
    return undefined;
  }
  return `${path || "document"}: ${JSON.stringify(want)} != ${JSON.stringify(got)}`;
}

const render = (view: (phase: { value: number }) => unknown, phase: { value: number }) => new Headless(() => view(phase));
const results: Record<string, { follows: true } | { follows: false; why: string } | { error: string }> = {};
let follows = 0, ignored = 0, errors = 0;
const started = performance.now();
for (const c of cases) {
  // The structural cases (no fixture) run with any choice of fixtures.
  if (fixtures && c.fixture && !fixtures.includes(c.fixture)) continue;
  if (filter && !c.name.includes(filter)) continue;
  try {
    const phase = signal(c.steps[0]!);
    const live = render(c.view, phase);
    const documents = [structuredClone(live.document)];
    for (const step of c.steps.slice(1)) {
      phase.value = step;
      live.refresh();
      documents.push(structuredClone(live.document));
    }
    const fresh = new Map<number, unknown>();
    const freshAt = (step: number) => fresh.get(step) ?? fresh.set(step, structuredClone(render(c.view, signal(step)).document)).get(step);
    const unstable = difference(documents[0], freshAt(c.steps[0]!));
    if (unstable) throw new Error(`two fresh renders differ: ${unstable}`);
    let why: string | undefined;
    for (let i = 1; i < c.steps.length && !why; i++) {
      const found = difference(freshAt(c.steps[i]!), documents[i]);
      if (found) why = `after phase ${c.steps[i - 1]} -> ${c.steps[i]}: ${found}`;
    }
    if (why) { results[c.name] = { follows: false, why }; ignored++; }
    else { results[c.name] = { follows: true }; follows++; }
  } catch (error) {
    results[c.name] = { error: String((error as Error)?.message ?? error) };
    errors++;
  }
}
ensureDir(out);
writeFileSync(out, JSON.stringify({ version: 1, cases: results }));
console.log(`${follows + ignored + errors} cases in ${Math.round(performance.now() - started)} ms: TSX follows ${follows}, ignores ${ignored} after mount, throws on ${errors} -> ${out}`);
