// Holds what the Rust runtime exposes to rust/parity/inventory.json: every intrinsic element and
// component with every prop and every value of its unions, every event, AppHandle method, AppOptions
// field, function, class and constant, but what rust/parity/exclusions.ts leaves out with a reason.
//   bun rust/parity/coverage.ts                      (runs `cargo run -p tarve-parity --bin tarve-surface`)
//   bun rust/parity/coverage.ts --surface <file>     (a surface JSON written before)
//
// The runtime describes itself with `tarve::surface::describe() -> serde_json::Value`, built from
// the same tables its `view!` macro and components are generated from (not written by hand):
//   {
//     "elements":   { "<tag>":  { "props": { "<TSX name>": { "values"?: [<every literal accepted>] } } } },
//     "components": { "<Name>": { "props": { … as elements } } },
//     "events":     ["onClick", …],          handler names `tarve::testing::Headless::fire` takes
//     "appHandle":  ["focus", "on_open_url", …],   methods of the app handle (snake_case)
//     "appOptions": ["renderer", "max_fps", …],    fields of the app options (snake_case)
//     "functions":  ["signal", "create_ref", …],   (snake_case)
//     "classes":    ["Signal", "Path2D", …],
//     "values":     ["DARK_THEME" or "dark_theme", …]
//   }
// Element, component, prop, event and union value names are the TSX ones (view! keeps them);
// everything else is Rust's snake_case of the TypeScript name.
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { exclusionFor, EXCLUSIONS } from "./exclusions";
import type { Inventory } from "./inventory";
import { PARITY, ROOT } from "./lib/project";

interface RustProp { values?: (string | number | boolean)[] }
export interface RustSurface {
  elements?: Record<string, { props?: Record<string, RustProp> }>;
  components?: Record<string, { props?: Record<string, RustProp> }>;
  events?: string[];
  appHandle?: string[];
  appOptions?: string[];
  functions?: string[];
  classes?: string[];
  values?: string[];
}

const snake = (name: string) => name.replace(/([a-z0-9])([A-Z])/g, "$1_$2").replace(/([A-Z])([A-Z][a-z])/g, "$1_$2").toLowerCase();

export function coverage(inventory: Inventory, rust: RustSurface): { missing: string[]; excluded: string[]; required: number } {
  const missing: string[] = [];
  const excluded: string[] = [];
  let required = 0;
  const need = (path: string, present: boolean, detail = "") => {
    const reason = exclusionFor(path);
    if (reason !== undefined) { excluded.push(path); return; }
    required++;
    if (!present) missing.push(detail ? `${path} ${detail}` : path);
  };
  for (const group of ["elements", "components"] as const) {
    for (const [name, surface] of Object.entries(inventory[group])) {
      const own = rust[group]?.[name];
      need(`${group}.${name}`, !!own);
      if (!own) continue;
      for (const [prop, info] of Object.entries(surface.props)) {
        const path = `${group}.${name}.props.${prop}`;
        const rustProp = own.props?.[prop];
        need(path, !!rustProp, `(${info.type})`);
        if (!rustProp || !info.values) continue;
        const accepted = new Set((rustProp.values ?? []).map(value => JSON.stringify(value)));
        const lacking = info.values.filter(value => !accepted.has(JSON.stringify(value)));
        need(`${path}.values`, lacking.length === 0, `lacks ${lacking.map(value => JSON.stringify(value)).join(", ")}`);
      }
    }
  }
  const names = (list: string[] | undefined) => new Set(list ?? []);
  const events = names(rust.events);
  for (const event of Object.keys(inventory.events)) need(`events.${event}`, events.has(event));
  const handle = names(rust.appHandle);
  for (const member of Object.keys(inventory.appHandle)) need(`appHandle.${member}`, handle.has(snake(member)), `(Rust: ${snake(member)})`);
  const options = names(rust.appOptions);
  for (const option of Object.keys(inventory.appOptions)) need(`appOptions.${option}`, options.has(snake(option)), `(Rust: ${snake(option)})`);
  const functions = names(rust.functions);
  for (const fn of Object.keys(inventory.functions)) need(`functions.${fn}`, functions.has(snake(fn)), `(Rust: ${snake(fn)})`);
  const classes = names(rust.classes);
  for (const cls of Object.keys(inventory.classes)) need(`classes.${cls}`, classes.has(cls));
  const values = names(rust.values);
  for (const value of Object.keys(inventory.values)) need(`values.${value}`, values.has(snake(value)) || values.has(snake(value).toUpperCase()) || values.has(value), `(Rust: ${snake(value).toUpperCase()} or ${snake(value)})`);
  return { missing, excluded, required };
}

if (import.meta.main) {
  const args = process.argv.slice(2);
  const at = args.indexOf("--surface");
  let text: string;
  if (at >= 0) text = readFileSync(args[at + 1]!, "utf8");
  else {
    const run = spawnSync("cargo", ["run", "--quiet", "--manifest-path", join(ROOT, "rust", "Cargo.toml"), "-p", "tarve-parity", "--bin", "tarve-surface"], { encoding: "utf8", maxBuffer: 1 << 28 });
    if (run.status !== 0) {
      console.error(`cargo run -p tarve-parity --bin tarve-surface failed (status ${run.status}):\n${run.stderr}`);
      process.exit(2);
    }
    text = run.stdout;
  }
  const inventory: Inventory = JSON.parse(readFileSync(join(PARITY, "inventory.json"), "utf8"));
  const unused = Object.keys(EXCLUSIONS).filter(key => !key.endsWith("*") && !key.split(".").reduce<unknown>((node, part) => (node as Record<string, unknown> | undefined)?.[part], inventory));
  const { missing, excluded, required } = coverage(inventory, JSON.parse(text) as RustSurface);
  for (const path of missing) console.log("missing:", path);
  if (unused.length) console.log(`exclusions naming nothing in the inventory (remove them): ${unused.join(", ")}`);
  console.log(`${required - missing.length} of ${required} required entries provided, ${missing.length} missing, ${excluded.length} excluded (rust/parity/exclusions.ts)`);
  process.exit(missing.length || unused.length ? 1 : 0);
}
