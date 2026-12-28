// Renders every generated scenario (rust/parity/generated/index.ts) headless and writes the
// documents the TypeScript runtime compiles them to: the golden the Rust side is compared with.
//   bun rust/parity/dump.tsx [--out rust/parity/out/golden.json] [--filter <text>] [--fixtures Button,div] [--matrix | --events]
// Each scenario: { name, source, viewport?, steps: [{ fire: { target, position, handler, args } }
// | { advance } | { resize }], documents: [initial, after step 1, …] }. `--matrix`: the style and
// class matrix's scenarios (generated/matrix) instead; `--events`: the event check's
// (generated/events), each driven with events here (lib/events.ts), its steps chosen from the
// handlers its nodes hold.
import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { withCanvasOps } from "./lib/canvas-list";
import { runEvents } from "./lib/events";
import { Headless } from "./lib/headless";
import { Text } from "@tarve/core";
import { ensureDir, PARITY } from "./lib/project";
import type { GeneratedScenario } from "./lib/scenario";

const args = process.argv.slice(2);
const { scenarios } = (await import(args.includes("--matrix") ? "./generated/matrix/index" : args.includes("--events") ? "./generated/events/index" : "./generated/index")) as { scenarios: GeneratedScenario[] };
const option = (name: string) => { const at = args.indexOf(name); return at >= 0 ? args[at + 1] : undefined; };
const out = option("--out") ?? join(PARITY, "out", "golden.json");
const filter = option("--filter");
const fixtures = option("--fixtures")?.split(",").map(name => name.trim());
// `--only style.content,class object-none`: a matrix sweep's other instances left out (placeholders,
// as TARVE_PARITY_MATRIX_ONLY leaves them out of the Rust build), its scenarios of one other instance skipped.
const only = option("--only") ? new Set(option("--only")!.split(",").map(label => label.trim())) : undefined;
const placeholder = (index: number) => <Text id={`matrix-left-out-${index}`}>left out</Text>;

export interface GoldenScenario {
  name: string;
  source: string;
  viewport?: { width: number; height: number };
  steps: Record<string, unknown>[];
  /** A sweep's instance labels (compare.ts reports a difference per instance). */
  instances?: string[];
  /** A matrix sweep's instances TSX cannot render, each a placeholder (`left out`) instead. */
  leftOut?: { label: string; error: string }[];
  /** An event check scenario: compare.ts also follows its nodes and focus from step to step. */
  events?: true;
  /** The step TSX failed at, and why TSX does not replay its own steps the same way (lib/events.ts). */
  stopped?: string;
  unstable?: string;
  documents: unknown[];
}

const golden: GoldenScenario[] = [];
const failures: string[] = [];
const failed: { name: string; error: string }[] = [];
const message = (error: unknown) => String((error as Error)?.message ?? error);
const started = performance.now();
for (const scenario of scenarios) {
  if (filter && !scenario.name.includes(filter)) continue;
  if (fixtures && !fixtures.includes(scenario.name.split("/")[0]!)) continue;
  if (only && !scenario.parts && !only.has(scenario.name.split("/matrix:")[1] ?? "")) continue;
  const kept = (index: number) => !only || only.has(scenario.instances![index]!);
  const run = async (view: () => unknown) => {
    const session = new Headless(view, scenario.viewport);
    const documents = [withCanvasOps(structuredClone(session.document))];
    const steps: Record<string, unknown>[] = [];
    for (const step of scenario.steps) {
      steps.push(await session.step(step));
      documents.push(withCanvasOps(structuredClone(session.document)));
    }
    return { documents, steps };
  };
  try {
    if (scenario.events) {
      const result = await runEvents(scenario.make, scenario.viewport, scenario.script);
      golden.push({ name: scenario.name, source: scenario.source, ...scenario.viewport ? { viewport: scenario.viewport } : {}, events: true, ...result });
      continue;
    }
    let leftOut: GoldenScenario["leftOut"];
    let result: Awaited<ReturnType<typeof run>>;
    try {
      result = await run(only && scenario.parts ? () => scenario.window!(scenario.parts!.map((part, index) => kept(index) ? part() : placeholder(index))) : scenario.make());
    } catch (error) {
      // A matrix sweep: each instance TSX cannot render on its own is left out, a placeholder in
      // its place (as TARVE_PARITY_MATRIX_SKIP leaves it out of the Rust build), and the rest rendered.
      const { parts, window, instances } = scenario;
      if (!parts || !window || !instances) throw error;
      const crashing = new Map<number, string>();
      parts.forEach((part, index) => {
        if (!kept(index)) return;
        try { new Headless(() => window([part()]), scenario.viewport); } catch (alone) { crashing.set(index, message(alone)); }
      });
      if (!crashing.size) throw error;
      leftOut = [...crashing].map(([index, why]) => ({ label: instances[index]!, error: why }));
      result = await run(() => window(parts.map((part, index) => crashing.has(index) || !kept(index) ? placeholder(index) : part())));
    }
    golden.push({ name: scenario.name, source: scenario.source, ...scenario.viewport ? { viewport: scenario.viewport } : {}, steps: result.steps, ...scenario.instances ? { instances: scenario.instances } : {}, ...leftOut ? { leftOut } : {}, documents: result.documents });
  } catch (error) {
    failures.push(`${scenario.name} (${scenario.source}): ${(error as Error)?.stack ?? error}`);
    failed.push({ name: scenario.name, error: message(error) });
  }
}
ensureDir(out);
writeFileSync(out, JSON.stringify({ version: 1, scenarios: golden, failed }));
console.log(`${golden.length} scenarios, ${golden.reduce((n, s) => n + s.documents.length, 0)} documents in ${Math.round(performance.now() - started)} ms -> ${out}${golden.some(s => s.leftOut) ? `; ${golden.reduce((n, s) => n + (s.leftOut?.length ?? 0), 0)} matrix instances TSX cannot render left out` : ""}`);
if (failures.length) {
  console.error(`${failures.length} scenarios failed to render:\n${failures.join("\n")}`);
  process.exit(1);
}
