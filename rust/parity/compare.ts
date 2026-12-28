// Compares the Rust runtime's documents with the TypeScript golden, scenario by scenario, and prints
// the first difference of each with its path; a sweep's (one document, an instance per child of its
// window) the first difference of each instance, named `Fixture/sweep[label]#0`. A matrix instance
// of an exempt label (lib/exemptions.ts) is compared with its one allowed difference taken out, and
// so is a node a node exemption covers, in any scenario, and an event scenario's steps a step
// exemption names.
// An event check scenario (lib/events.ts) is also followed from step to step while its documents
// are the same: `node lost` when a node TSX keeps (its id stays) is another node in Rust, and
// `focus lost` when that node is the one focused (the last `onFocus` fired, until its `onBlur`);
// the first of each kind is reported.
//   bun rust/parity/compare.ts <golden.json> <actual.json> [--filter <text>] [--fixtures Button,div]
// actual.json has golden.json's shape: { scenarios: [{ name, documents: [...], error? }] }.
import { readFileSync } from "node:fs";
import { compareDocuments, compareInstances, formatDifference, isPathId, pairedIds } from "./lib/compare";
import { applyExemption, applyNodeExemptions, exemptionOf, movedFrom, STEP_EXEMPTIONS, throwExemptionOf, tradeState } from "./lib/exemptions";

/** `churn` (Rust's, with `tarve::testing::Headless::commands`): per step, the native ids removed and created again, and whether the root was replaced. */
interface Churn { recreated: string[]; replaced: boolean }
/** `tsScene3d` (Rust's, tests/parity.rs `scene3d_read`): per TSX document, what native reads each of its `scene3d` as, by JSON pointer (`null`: none). */
interface Run { name: string; documents?: unknown[]; error?: string; instances?: string[]; events?: boolean; steps?: Record<string, unknown>[]; unstable?: string; churn?: Churn[]; tsScene3d?: Record<string, unknown>[] }
/** `exempted`: the matrix instances that differ only as their exemption allows, and the scenarios a node exemption applied in (`Name (exemption)`); `unstable`: the event scenarios TSX does not replay the same way. */
export interface Report { compared: number; documents: number; failures: string[]; exempted: string[]; unstable: string[] }

const rootOf = (document: unknown) => (document as { root?: { children?: unknown[] } } | undefined)?.root;
const windowOf = (document: unknown) => {
  const window = (document as { window?: unknown } | undefined)?.window;
  return window && typeof window === "object" ? window as Record<string, unknown> : undefined;
};

/** Each node's kind by id. */
function kinds(document: unknown): Map<string, string> {
  const out = new Map<string, string>();
  const visit = (node: { id?: string; kind?: string; children?: unknown[] } | undefined) => {
    if (!node) return;
    if (node.id !== undefined) out.set(node.id, String(node.kind));
    for (const child of node.children ?? []) visit(child as never);
  };
  visit(rootOf(document) as never);
  return out;
}

const stepText = (step: Record<string, unknown> | undefined) => {
  const fire = step?.fire as { target: string; handler: string; args?: unknown[] } | undefined;
  if (fire) return `${fire.handler}(${(fire.args ?? []).map(a => JSON.stringify(a)).join(", ")}) at ${fire.target}`;
  return step && "advance" in step ? `${step.advance} ms pass` : JSON.stringify(step);
};

/** `document` with each `scene3d` `read` names (by JSON pointer) as native reads it: none where it reads none. */
function nativeScene3d(document: unknown, read: Record<string, unknown> | undefined): unknown {
  if (!read || !Object.keys(read).length) return document;
  const out = structuredClone(document);
  for (const [pointer, value] of Object.entries(read)) {
    const holder = pointer.split("/").slice(1, -1).reduce((at: any, key) => at?.[key], out) as Record<string, unknown> | undefined;
    if (!holder || !("scene3d" in holder)) continue;
    if (value === null) delete holder.scene3d;
    else holder.scene3d = value;
  }
  return out;
}

/**
 * The event check's failures of a scenario whose first `count` documents are the same on both
 * sides: the first step after which a node TSX keeps is another node in Rust, or one native removed
 * and created again with its id (`churn`; its outermost such nodes), the first after which the
 * focused one is another (reported as that alone), and the first that replaced native's whole tree.
 * `moves` (a step exemption's) names per step the TSX rows that may take the Rust partners of others.
 */
function continuity(name: string, steps: Record<string, unknown>[], wanted: unknown[], gotten: unknown[], count: number, churn: Churn[] | undefined, moves: Record<number, [string, string][]> = {}): string[] {
  const out: string[] = [];
  let focusLost = false, nodeLost = false, rootReplaced = false;
  let focus: { ts: string; rust: string } | undefined;
  let pairs = pairedIds(wanted[0], gotten[0]);
  let kindBefore = kinds(wanted[0]);
  for (let i = 1; i < count; i++) {
    const step = steps[i - 1], fire = step?.fire as { target: string; handler: string } | undefined;
    const next = pairedIds(wanted[i], gotten[i]);
    const where = `${name}#${i} (after step ${i}: ${stepText(step)})`;
    const kind = kinds(wanted[i]);
    // An id TSX had that changes kind makes TSX send its whole tree again (reconciler/diff.ts
    // KIND_CHANGED, app/shadow.ts `update`): it keeps no node at that step.
    const tsReplaced = [...kind].some(([ts, k]) => kindBefore.has(ts) && kindBefore.get(ts) !== k);
    const kept = (ts: string) => !tsReplaced && kind.has(ts);
    // A TSX node's Rust id: its partner's, or the markup's own id, which both sides give alike.
    const rustOf = (ids: Map<string, string>, ts: string) => isPathId(ts) ? ids.get(ts) : ts;
    const remade = new Set(churn?.[i - 1]?.recreated ?? []);
    // The node a focus step fires at has the focus, on each side, until a blur step at it.
    if (fire?.handler === "onFocus" && kindBefore.has(fire.target) && !focusLost) focus = { ts: fire.target, rust: rustOf(pairs, fire.target)! };
    if (fire?.handler === "onBlur" && focus?.ts === fire.target) focus = undefined;
    let unfocused: string | undefined;
    // A row a step exemption moves: its nodes' partners are those of the row it names.
    const moved = (ts: string) => {
      const from = movedFrom(moves[i] ?? [], ts);
      return from !== undefined && rustOf(next, ts) === rustOf(pairs, from);
    };
    if (focus) {
      const now = rustOf(next, focus.ts);
      if (!kept(focus.ts)) focus = undefined;
      // TSX's focus stays at the row's place, Rust's goes with the row.
      else if (moved(focus.ts)) focus = undefined;
      else if (now !== focus.rust || remade.has(now!)) {
        out.push(`${where}: focus lost: TSX keeps the focused node ${focus.ts} (${kind.get(focus.ts)}); Rust's ${focus.rust} ${now === focus.rust ? "was removed and created again" : `is ${now} now`}`);
        unfocused = focus.ts;
        focus = undefined;
        focusLost = true;
      }
    }
    if (!nodeLost) {
      const outermostOf = (changed: string[]) => changed.filter(ts => !changed.includes(ts.slice(0, ts.lastIndexOf("/"))));
      const named = (outermost: string[], ids: (ts: string) => string) => `${outermost.slice(0, 3).map(ts => `${ts} (${kind.get(ts)}) ${ids(ts)}`).join(", ")}${outermost.length > 3 ? `, … (${outermost.length} outermost)` : ""}`;
      const changed = [...pairs].filter(([ts, rust]) => ts !== unfocused && kept(ts) && next.get(ts) !== rust && !moved(ts)).map(([ts]) => ts);
      const byRust = new Map([...pairs].map(([ts, rust]) => [rust, ts]));
      const tsOf = (rust: string) => byRust.get(rust) ?? (!isPathId(rust) && kindBefore.has(rust) ? rust : undefined);
      const recreated = [...remade].map(tsOf).filter((ts): ts is string => ts !== undefined && ts !== unfocused && kept(ts) && rustOf(next, ts) === rustOf(pairs, ts));
      const plural = (n: number) => `${n} node${n === 1 ? "" : "s"} TSX keeps ${n === 1 ? "is" : "are"}`;
      if (changed.length) {
        out.push(`${where}: node lost: ${plural(changed.length)} new in Rust: ${named(outermostOf(changed), ts => `${pairs.get(ts)} -> ${next.get(ts)}`)}`);
        nodeLost = true;
      } else if (recreated.length) {
        out.push(`${where}: node lost: ${plural(recreated.length)} removed and created again by Rust with the same id: ${named(outermostOf(recreated), ts => rustOf(pairs, ts)!)}`);
        nodeLost = true;
      }
    }
    const root = (rootOf(wanted[i]) as { id?: string } | undefined)?.id;
    if (!rootReplaced && churn?.[i - 1]?.replaced && root !== undefined && kept(root)) {
      out.push(`${where}: root replaced: Rust sent native a whole new tree (Command::Update) where TSX keeps its root ${root}`);
      rootReplaced = true;
    }
    pairs = next;
    kindBefore = kind;
  }
  return out;
}

export function compareRuns(golden: Run[], actual: Run[], filter?: string, fixtures?: string[]): Report {
  const byName = new Map(actual.map(run => [run.name, run]));
  const failures: string[] = [], exempted: string[] = [], unstable: string[] = [];
  let compared = 0, documents = 0;
  for (const want of golden) {
    if (filter && !want.name.includes(filter)) continue;
    if (fixtures && !fixtures.includes(want.name.split("/")[0]!)) continue;
    compared++;
    const got = byName.get(want.name);
    byName.delete(want.name);
    if (!got) { failures.push(`${want.name}: not rendered by Rust`); continue; }
    if (want.unstable) { unstable.push(`${want.name}: ${want.unstable}`); continue; }
    if (got.error) { failures.push(`${want.name}: Rust failed: ${got.error}`); continue; }
    // Each TSX `scene3d` as native reads it: Rust builds it as native's types (lib/compare.ts header).
    let wanted = (want.documents ?? []).map((document, i) => nativeScene3d(document, got.tsScene3d?.[i])), gotten = got.documents ?? [];
    // The node exemptions, each in the scenarios it covers (lib/exemptions.ts NODE_EXEMPTIONS).
    const nodeExempted = wanted.map((document, i) => applyNodeExemptions(document, gotten[i], want.name));
    wanted = nodeExempted.map(e => e.ts);
    gotten = gotten.map((document, i) => i < nodeExempted.length ? nodeExempted[i]!.rust : document);
    const nodeExempt = new Set(nodeExempted.flatMap(e => e.applied));
    if (nodeExempt.size) exempted.push(`${want.name} (${[...nodeExempt].join(", ")})`);
    // A step exemption of the scenario (lib/exemptions.ts STEP_EXEMPTIONS): TSX's documents with its trades made.
    const steps = want.events ? STEP_EXEMPTIONS.find(e => e.scenario === want.name) : undefined;
    if (steps && wanted.length > steps.trade.from) {
      wanted = wanted.map((document, i) => i >= steps.trade.from ? tradeState(steps, document) : document);
      exempted.push(`${want.name} (step exemption)`);
    }
    if (want.instances && wanted.length === 1 && gotten.length === 1) {
      let found = compareInstances(wanted[0], gotten[0], want.instances.length);
      const exempt = found?.filter(f => f.index >= 0 && exemptionOf(want.instances![f.index]!)) ?? [];
      if (found && exempt.length) {
        // Each exempt instance again with its allowed difference out (the window's child after the target).
        const [ts, rust] = [structuredClone(wanted[0]), structuredClone(gotten[0])];
        for (const { index } of exempt) applyExemption(exemptionOf(want.instances[index]!)!, rootOf(ts)?.children?.[index + 1], rootOf(rust)?.children?.[index + 1]);
        const again = compareInstances(ts, rust, want.instances.length);
        if (again) {
          for (const { index } of exempt) if (!again.some(f => f.index === index)) exempted.push(`${want.name}[${want.instances[index]}]`);
          found = again;
        }
      }
      if (found) {
        documents++;
        for (const { index, difference } of found) failures.push(formatDifference(`${want.name}${index < 0 ? "" : `[${want.instances[index]}]`}#0`, difference));
        continue;
      }
    }
    // A matrix scenario of one instance: its label after `/matrix:`.
    const exemption = exemptionOf(want.name.split("/matrix:")[1] ?? "");
    let allowed = false;
    if (exemption && wanted.some((document, i) => compareDocuments(document, gotten[i]))) {
      [wanted, gotten] = [structuredClone(wanted), structuredClone(gotten)];
      wanted.forEach((document, i) => {
        applyExemption(exemption, rootOf(document), rootOf(gotten[i]));
        const [ts, rust] = [windowOf(document), windowOf(gotten[i])];
        if (ts && rust) exemption.window?.(ts, rust);
      });
      allowed = true;
    }
    let differs = false, same = 0;
    for (let i = 0; i < wanted.length; i++) {
      documents++;
      if (i >= gotten.length) { failures.push(`${want.name}#${i}: Rust gave ${gotten.length} documents, TypeScript ${wanted.length}`); differs = true; break; }
      const difference = compareDocuments(wanted[i], gotten[i]);
      if (difference) { failures.push(formatDifference(`${want.name}#${i}${i ? ` (after step ${i}${want.events ? `: ${stepText(want.steps?.[i - 1])}` : ""})` : ""}`, difference)); differs = true; break; }
      same = i + 1;
    }
    if (want.events) failures.push(...continuity(want.name, want.steps ?? [], wanted, gotten, same, got.churn, steps?.moves));
    if (gotten.length > wanted.length) { failures.push(`${want.name}: Rust gave ${gotten.length} documents, TypeScript ${wanted.length}`); differs = true; }
    if (allowed && !differs) exempted.push(want.name);
  }
  for (const [name, got] of byName) {
    if (filter && !name.includes(filter)) continue;
    // A scenario TSX throws on (lib/exemptions.ts THROW_EXEMPTIONS), rendered by Rust.
    if (throwExemptionOf(name) && !got.error && got.documents?.length) exempted.push(`${name} (TSX throws)`);
    else failures.push(`${name}: rendered by Rust, not in the golden`);
  }
  return { compared, documents, failures, exempted, unstable };
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const at = args.indexOf("--filter");
  const filter = at >= 0 ? args[at + 1] : undefined;
  const fixturesAt = args.indexOf("--fixtures");
  const fixtures = fixturesAt >= 0 ? args[fixturesAt + 1]?.split(",").map(name => name.trim()) : undefined;
  const [goldenFile, actualFile] = args.filter((arg, i) => !arg.startsWith("--") && args[i - 1] !== "--filter" && args[i - 1] !== "--fixtures");
  if (!goldenFile || !actualFile) {
    console.error("usage: bun rust/parity/compare.ts <golden.json> <actual.json> [--filter <text>]");
    process.exit(2);
  }
  const read = (file: string) => (JSON.parse(readFileSync(file, "utf8")) as { scenarios: Run[] }).scenarios;
  const report = compareRuns(read(goldenFile), read(actualFile), filter, fixtures);
  for (const failure of report.failures) console.log(failure);
  if (report.exempted.length) console.log(`${report.exempted.length} matrix instances or scenarios with a difference lib/exemptions.ts allows taken out`);
  if (report.unstable.length) console.log(`${report.unstable.length} event scenarios not compared, TSX does not replay them the same way:\n  ${report.unstable.join("\n  ")}`);
  console.log(`${report.compared} scenarios, ${report.documents} documents compared: ${report.failures.length ? `${report.failures.length} differ` : "all equal"}`);
  process.exit(report.failures.length ? 1 : 0);
}
