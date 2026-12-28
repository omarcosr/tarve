// What a frozen copy holds, to rerun only what changed since (run from the frozen copy):
//   bun rust/parity/run/manifest.ts write <MANIFEST.json>             hashes of every file the run reads
//   bun rust/parity/run/manifest.ts changed <old.json> <new.json>     the fixtures to run again, and why
// A fixture's own files: its fixture source, its generated modules, and the runtime file of its
// surface (Rust: the file declaring the component or element; TSX: the file exporting the
// component), with the runtime files of the surfaces those name in turn. The generator's own files
// count through what they generate. Any other file read (runtime, macros, native, harness) is
// shared: a change to one reruns every fixture.
import { readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";

const ROOTS = ["rust/tarve/src", "rust/tarve-macros/src", "rust/parity", "native/src", "native/crates", "native/Cargo.toml", "rust/Cargo.toml", "packages/core/src", "packages/core/package.json"];
const SKIP = /[\\/](out|target|node_modules|tokencheck|bench|\.cache)[\\/]|\.test\.tsx?$|[\\/]tests?[\\/]|[\\/_]tests?\.rs$|[\\/]vendor[\\/]/;
const GENERATOR = /^rust\/parity\/(generate\.ts|inventory\.(ts|json)|coverage\.(ts|json)|exclusions\.ts|lib\/(rust-emit|reactive|style-keys|samples|project|matrix)\.ts)$/;
const walk = (path: string): string[] => {
  try { if (statSync(path).isFile()) return [path]; } catch { return []; }
  return readdirSync(path, { withFileTypes: true }).flatMap(e => join(path, e.name)).flatMap(p => SKIP.test(p + (statSync(p).isDirectory() ? "/" : "")) ? [] : walk(p));
};
const unix = (p: string) => relative(".", p).replaceAll("\\", "/");

function fixtures(): Map<string, string[]> {
  const own = new Map<string, string[]>();
  const index = (file: string) => new Map([...readFileSync(file, "utf8").matchAll(/^\s*\/\/\/ (.+)\r?\n(?:\s*#\[.*\]\r?\n)*\s*pub mod (\w+);/gm)].map(m => [m[1]!.trim(), m[2]!]));
  const parity = index("rust/parity/src/fixtures/mod.rs"), reactive = index("rust/parity/src/reactive/mod.rs");
  const rust = walk("rust/tarve/src").filter(f => f.endsWith(".rs")).map(f => [unix(f), readFileSync(f, "utf8")] as const);
  const ts = walk("packages/core/src").filter(f => /\.tsx?$/.test(f)).map(f => [unix(f), readFileSync(f, "utf8")] as const);
  const declaring = (name: string): string[] => {
    const element = /^[a-z]/.test(name);
    const r = rust.filter(([, t]) => element
      ? new RegExp(`pub fn (r#)?${name}(<[^>]*>)?\\(props: ElementProps|^\\s+(r#)?${name}: [A-Z]\\w* = `, "m").test(t)
      : new RegExp(`pub fn ${name}(<[^>]*>)?\\(`).test(t)).map(([f]) => f);
    const s = element ? [] : ts.filter(([, t]) => new RegExp(`export (async )?function ${name}\\b|export const ${name}\\b`).test(t)).map(([f]) => f);
    return [...r, ...s];
  };
  const names = [...parity.keys()];
  const surfaceFiles = new Map(names.map(n => [n, declaring(n)]));
  for (const name of names) {
    // The surfaces its runtime files name (`Button` inside Dialog), to a fixed point.
    const files = new Set(surfaceFiles.get(name));
    for (let grew = true; grew;) {
      grew = false;
      for (const file of [...files]) {
        const text = (rust.find(([f]) => f === file) ?? ts.find(([f]) => f === file))?.[1] ?? "";
        for (const other of names) if (/^[A-Z]/.test(other) && new RegExp(`\\b${other}\\b`).test(text)) for (const f of surfaceFiles.get(other)!) if (!files.has(f)) { files.add(f); grew = true; }
      }
    }
    const kind = /^[a-z]/.test(name) ? "elements" : "components";
    own.set(name, [
      `rust/parity/fixtures/${kind}/${name}.tsx`, `rust/parity/src/fixtures/${parity.get(name)}.rs`,
      ...reactive.has(name) ? [`rust/parity/src/reactive/${reactive.get(name)}.rs`] : [],
      `rust/parity/generated/${kind}/${name}.tsx`, `rust/parity/generated/reactive/${kind}/${name}.tsx`,
      ...files,
    ]);
  }
  return own;
}

const [command, a, b] = process.argv.slice(2);
if (command === "write") {
  const hashes: Record<string, string> = {};
  for (const root of ROOTS) for (const f of walk(root)) hashes[unix(f)] = Bun.hash(readFileSync(f)).toString(16);
  writeFileSync(a!, JSON.stringify({ written: new Date().toISOString(), hashes, fixtures: Object.fromEntries(fixtures()) }));
  console.log(`${Object.keys(hashes).length} files hashed -> ${a}`);
} else if (command === "changed") {
  const before = JSON.parse(readFileSync(a!, "utf8")), after = JSON.parse(readFileSync(b!, "utf8"));
  const files = new Set([...Object.keys(before.hashes), ...Object.keys(after.hashes)].filter(f => before.hashes[f] !== after.hashes[f]));
  const owned = new Set(Object.values(after.fixtures as Record<string, string[]>).flat());
  const shared = [...files].filter(f => !owned.has(f) && !GENERATOR.test(f) && !/^rust\/parity\/(src\/(fixtures|reactive|matrix|matrix_reactive)|generated)\//.test(f));
  const rerun = Object.entries(after.fixtures as Record<string, string[]>).filter(([name, own]) => shared.length || !before.fixtures[name] || own.some(f => files.has(f))).map(([name]) => name);
  console.error(`${files.size} files changed; shared: ${shared.length ? shared.slice(0, 12).join(", ") + (shared.length > 12 ? ` and ${shared.length - 12} more` : "") + " (every fixture runs)" : "none"}; ${rerun.length} fixtures to run again`);
  console.log(rerun.join(","));
} else {
  console.error("usage: bun rust/parity/run/manifest.ts write <file> | changed <old> <new>");
  process.exit(2);
}
