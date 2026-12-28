// Every deliberate difference between the Rust runtime and TSX, one line each with where it is
// written, for the final report:
//   bun rust/parity/differences.ts [--reactive <reactive-ts.json>] [--out <file>]
//   <file:line>\t<kind>\t<what>: <why>
// Kinds:
//   excluded   @tarve/core surface Rust does not provide (rust/parity/exclusions.ts)
//   compared   what the comparers accept as the same though written differently (lib/compare.ts's
//              header, bind.rs `first_difference`)
//   exempt     reactive cases TSX itself does not follow or cannot render (rust/parity/reactive.tsx,
//              run here unless --reactive names its output), at the fixture's base
//   matrix     a style or class matrix label's one allowed difference (lib/exemptions.ts)
//   node       a node's one allowed difference, wherever it shows or in the scenarios it names (lib/exemptions.ts NODE_EXEMPTIONS)
//   steps      an event scenario's allowed differences at the steps it names (lib/exemptions.ts STEP_EXEMPTIONS)
//   throws     a scenario TSX throws on and Rust renders, not compared (lib/exemptions.ts THROW_EXEMPTIONS)
//   refused    a host key `view!` and `style!` refuse, which the matrix therefore leaves out
//              (tarve-style host.rs `MARKUP_REFUSALS`, with what markup writes instead)
//   left out   matrix instances left out on both sides (lib/matrix.ts `MATRIX_LEFT_OUT`)
//   port       a port's own statement of a difference: a `//!` or `///` line under rust/tarve/src
//              starting `Differs from TSX:` (ports/BRIEF.md)
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { ROOT, PARITY } from "./lib/project";
import { cases } from "./generated/reactive/index";
import { EXEMPTIONS, NODE_EXEMPTIONS, STEP_EXEMPTIONS, THROW_EXEMPTIONS } from "./lib/exemptions";
import { MARKUP_REFUSALS, MATRIX_LEFT_OUT } from "./lib/matrix";

const args = process.argv.slice(2);
const option = (name: string) => { const at = args.indexOf(name); return at >= 0 ? args[at + 1] : undefined; };
const rel = (file: string) => relative(ROOT, file).replaceAll("\\", "/");
const lines: string[] = [];
const add = (file: string, line: number, kind: string, text: string) => lines.push(`${rel(file)}:${line}\t${kind}\t${text.replace(/\s+/g, " ").trim()}`);
const numbered = (file: string) => readFileSync(file, "utf8").split(/\r?\n/);

// Exclusions: `"path": "why",`.
const exclusions = join(PARITY, "exclusions.ts");
numbered(exclusions).forEach((line, i) => {
  const m = /^\s*"([^"]+)": "((?:[^"\\]|\\.)*)",?\s*$/.exec(line);
  if (m) add(exclusions, i + 1, "excluded", `${m[1]}: ${JSON.parse(`"${m[2]}"`)}`);
});

// The comparers' allowances: lib/compare.ts's header bullets (a bullet's continuation lines joined).
const compare = join(PARITY, "lib", "compare.ts");
let bullet: { line: number; text: string } | undefined;
for (const [i, line] of numbered(compare).entries()) {
  if (!line.startsWith("//")) break;
  const start = /^\/\/\s+- (.*)$/.exec(line), more = /^\/\/\s{3,}(\S.*)$/.exec(line);
  if (start) { if (bullet) add(compare, bullet.line, "compared", `parity documents: ${bullet.text}`); bullet = { line: i + 1, text: start[1]! }; }
  else if (more && bullet) bullet.text += " " + more[1];
}
if (bullet) add(compare, bullet.line, "compared", `parity documents: ${bullet.text}`);
const bind = join(PARITY, "src", "bind.rs");
const bindLines = numbered(bind);
const fn = bindLines.findIndex(line => line.startsWith("pub fn first_difference"));
let doc = fn;
while (doc > 0 && bindLines[doc - 1]!.startsWith("///")) doc--;
add(bind, doc + 1, "compared", `reactive documents: ${bindLines.slice(doc, fn).map(line => line.replace(/^\/\/\/\s?/, "")).join(" ")}`);

// Exempt reactive cases, at the base of the fixture they come from.
let reactiveFile = option("--reactive");
if (!reactiveFile) {
  reactiveFile = join(process.env.TEMP ?? PARITY, `differences-reactive-${process.pid}.json`);
  const run = Bun.spawnSync(["bun", join(PARITY, "reactive.tsx"), "--out", reactiveFile], { cwd: ROOT, stdout: "inherit", stderr: "inherit" });
  if (run.exitCode !== 0) throw new Error("rust/parity/reactive.tsx failed");
}
const results = (JSON.parse(readFileSync(reactiveFile, "utf8")) as { cases: Record<string, { follows?: boolean; why?: string; error?: string }> }).cases;
const sourceOf = new Map<string, { file: string; line: number }>();
const baseOf = (fixture: string) => {
  if (!sourceOf.has(fixture)) {
    const kind = /^[a-z]/.test(fixture) ? "elements" : "components";
    const file = join(PARITY, "fixtures", kind, `${fixture}.tsx`);
    sourceOf.set(fixture, { file, line: numbered(file).findIndex(line => /^\s*base:/.test(line)) + 1 });
  }
  return sourceOf.get(fixture)!;
};
const generate = join(PARITY, "generate.ts");
for (const c of cases) {
  const result = results[c.name];
  if (!result || result.follows) continue;
  const at = c.fixture ? baseOf(c.fixture) : { file: generate, line: numbered(generate).findIndex(line => line.includes(JSON.stringify(c.name).slice(1, -1))) + 1 };
  const why = result.why !== undefined ? `TSX does not follow it either: ${result.why}` : `TSX cannot render it: ${String(result.error).split("\n")[0]}`;
  add(at.file, at.line, "exempt", `${c.name}: ${why}`);
}

// The matrix's exemptions, each at its declaration in lib/exemptions.ts.
const exemptionsFile = join(PARITY, "lib", "exemptions.ts");
const exemptionLines = numbered(exemptionsFile);
for (const e of EXEMPTIONS) {
  // At the key's name in its list (`"content"`, `"odd"`), else at the exemption's own declaration.
  const key = e.labels[0]!.replace(/^style\./, "");
  const line = exemptionLines.findIndex(l => l.includes(`"${key}"`)) + 1 || exemptionLines.findIndex(l => new RegExp(`^const ${key}\\b`).test(l)) + 1;
  add(exemptionsFile, line, "matrix", `${e.labels.join(", ")}: ${e.allowed}: ${e.reason}`);
}
for (const e of NODE_EXEMPTIONS) {
  const line = exemptionLines.findIndex(l => l.includes(`name: ${JSON.stringify(e.name)}`)) + 1;
  add(exemptionsFile, line, "node", `${e.nodes}: ${e.allowed}: ${e.reason}`);
}
for (const e of STEP_EXEMPTIONS) {
  const line = exemptionLines.findIndex(l => l.includes(`scenario: ${JSON.stringify(e.scenario)}`)) + 1;
  add(exemptionsFile, line, "steps", `${e.scenario}: ${e.allowed}: ${e.reason}`);
}
for (const e of THROW_EXEMPTIONS) {
  const line = exemptionLines.findIndex(l => l.includes(`throws: ${JSON.stringify(e.throws)}`)) + 1;
  add(exemptionsFile, line, "throws", `${e.scenarios.join(", ")}: TSX throws "${e.throws}"; not compared: ${e.reason}`);
}

// The host keys markup refuses, at their entry in host.rs, and the instances the matrix leaves out.
const hostFile = join(ROOT, "native", "crates", "tarve-style", "src", "host.rs");
for (const [key, { why, line }] of MARKUP_REFUSALS) add(hostFile, line, "refused", `style.${key}: \`view!\` and \`style!\` refuse it, so the matrix has no instance of it: ${why}`);
const matrixFile = join(PARITY, "lib", "matrix.ts");
const matrixLines = numbered(matrixFile);
for (const [surface, { labels, why }] of Object.entries(MATRIX_LEFT_OUT)) {
  add(matrixFile, matrixLines.findIndex(l => l.trim().startsWith(`${surface}: {`)) + 1, "left out", `${surface} ${labels.join(", ")}: left out of the matrix on both sides: ${why}`);
}

// The ports' own statements.
const walk = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap(e => e.isDirectory() ? walk(join(dir, e.name)) : e.name.endsWith(".rs") ? [join(dir, e.name)] : []);
for (const file of walk(join(ROOT, "rust", "tarve", "src"))) {
  const text = numbered(file);
  text.forEach((line, i) => {
    const m = /^\s*\/\/[!/]\s*Differs from TSX:\s*(.*)$/.exec(line);
    if (!m) return;
    let statement = m[1]!;
    for (let j = i + 1; j < text.length; j++) {
      const more = /^\s*\/\/[!/]\s*(\S.*)$/.exec(text[j]!);
      if (!more || /^Differs from TSX:/.test(more[1]!)) break;
      statement += " " + more[1];
    }
    add(file, i + 1, "port", statement);
  });
}

const counts = ["excluded", "compared", "exempt", "matrix", "steps", "throws", "refused", "left out", "port"].map(kind => `${lines.filter(l => l.split("\t")[1] === kind).length} ${kind}`).join(", ");
const text = lines.join("\n") + "\n";
const out = option("--out");
if (out) writeFileSync(out, text); else process.stdout.write(text);
console.error(`${lines.length} deliberate differences: ${counts}${out ? ` -> ${out}` : ""}`);
