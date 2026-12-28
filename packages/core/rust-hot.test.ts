import { afterAll, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { lineColumn, rustTokens, viewCalls, viewEdits } from "./rust-hot";

const root = mkdtempSync(join(tmpdir(), "tarve-rust-hot-test-"));
afterAll(() => rmSync(root, { recursive: true, force: true }));

const app = (body: string, rest = "let count = signal(0);") => `use tarve::prelude::*;

/// The app.
fn App() -> impl View {
    ${rest}
    view! {
        ${body}
    }
}
`;

test("an edit of a view's markup alone is that view's, named where its call starts", () => {
  const built = app('<div class="p-4">"Hello"</div>');
  const change = viewEdits(built, app('<div class="p-8">"Bye"</div>'));
  expect(change).toEqual({
    views: [{ line: 6, column: 5, built: { body: '\n        <div class="p-4">"Hello"</div>\n    ', column: 12 }, saved: { body: '\n        <div class="p-8">"Bye"</div>\n    ', column: 12 } }],
  });
});

test("code outside the markup, a view added and a macro's own view rebuild", () => {
  const built = app('<div>"x"</div>');
  expect(viewEdits(built, app('<div>"x"</div>', "let count = signal(1);"))).toEqual({ rebuild: "code outside the markup of `view!` changed" });
  expect(viewEdits(built, app('<div>{view! { <b/> }}</div>'))).toEqual({ rebuild: "a `view!` call was added or taken out" });
  const macro = (text: string) => `macro_rules! row { ($x:expr) => { view! { <b>${text}{$x}</b> } }; }`;
  expect(viewEdits(macro('"a"'), macro('"b"'))).toEqual({ rebuild: "a `view!` in a macro's definition changed" });
});

test("comments and spacing change no view; doc comments are code", () => {
  const built = app('<div>"x"</div>');
  expect(viewEdits(built, `// a note\n${built.replace('<div>"x"</div>', '<div>  "x" /* why */ </div>')}`)).toEqual({ views: [] });
  expect(viewEdits(built, built.replace("/// The app.", "/// The whole app."))).toEqual({ rebuild: "code outside the markup of `view!` changed" });
});

test("a syntax error in the markup that leaves its delimiters unbalanced rebuilds, for rustc to report it", () => {
  const change = viewEdits(app('<div>"x"</div>'), app('<div>{"x"</div>'));
  expect("rebuild" in change && change.rebuild).toContain("unclosed `{`");
});

test("tokens: strings, raw strings, chars and lifetimes do not unbalance delimiters", () => {
  const source = `fn f<'a>(s: &'a str) -> char { let _ = r#"{ " }"#; let _ = "}\\"{"; let _ = b'{'; let _ = '}'; let _ = 1.5e+3f64; '"' }`;
  const tokens = rustTokens(source);
  expect(tokens.map(token => token.text)).toContain(`r#"{ " }"#`);
  expect(tokens.map(token => token.text)).toContain("'a");
  expect(tokens.map(token => token.text)).toContain("'}'");
  expect(tokens.map(token => token.text)).toContain("1.5e+3f64");
  expect(viewCalls(tokens)).toEqual([]);
});

test("calls: a path's start, a call inside another's markup, columns in characters", () => {
  const source = `fn f() { let s = "𝓍𝓎"; ::tarve::view! { <div>{ tarve::view![<b/>] }</div> } }`;
  const tokens = rustTokens(source);
  const calls = viewCalls(tokens);
  expect(calls.map(call => tokens[call.first]!.text)).toEqual([":", "tarve"]);
  expect(calls.map(call => lineColumn(source, tokens[call.first]!.start))).toEqual([{ line: 1, column: 24 }, { line: 1, column: 48 }]);
});

// What `tarve dev` does around the app, with a stand-in for rustc and for the app (a pipe server
// answering as rust/tarve/src/hot.rs does), as one script run by Bun on the source and by Node.js
// on its bundle: a view's edit reaches the app without a build; a syntax error in a view is printed
// and the app stays; code changed outside the markup, and an edit saved while a build ran, rebuild.
const scenario = String.raw`
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
const [module, root] = process.argv.slice(2);
const { rustHot } = await import(pathToFileURL(module).href);
const check = (ok, what) => { if (!ok) { console.error("FAILED: " + what); process.exit(1); } };
const wait = async (ok, what) => { for (let i = 0; i < 500 && !ok(); i++) await new Promise(r => setTimeout(r, 10)); check(ok(), what); };
const pause = ms => new Promise(r => setTimeout(r, ms));
mkdirSync(join(root, "src"), { recursive: true });
const manifest = join(root, "Cargo.toml");
writeFileSync(manifest, '[package]\nname = "app"\nversion = "0.1.0"\n');
const source = join(root, "src", "main.rs");
const write = body => writeFileSync(source, "fn main() {\n    let view = view! { " + body + " };\n}\n");
write('<div>"Hello"</div>');
// rustc's stand-in: what __hot! answers, a text's new value, or the macro's error for "<<".
const rustc = join(root, "rustc.mjs");
writeFileSync(rustc, [
  'import { readFileSync, writeFileSync } from "node:fs";',
  'const text = readFileSync(process.argv[process.argv.length - 1], "utf8");',
  'const out = JSON.parse(/__hot!\\(("(?:[^"\\\\]|\\\\.)*")/.exec(text)[1]);',
  'const views = [...text.matchAll(/\\[("(?:[^"\\\\]|\\\\.)*") (\\d+) (\\d+) \\{\\n([\\s\\S]*?)\\n\\} \\{\\n([\\s\\S]*?)\\n\\}\\]/g)].map(([, file, line, column, , saved]) => ({',
  '  file: JSON.parse(file), line: +line, column: +column,',
  '  result: saved.includes("<<") ? { rebuild: "the view has errors: expected a tag name" } : { slots: [[0, JSON.parse(/"[^"]*"/.exec(saved)[0])]], extra: [], roots: [] },',
  '}));',
  'writeFileSync(out, JSON.stringify(views));',
].join("\n"));
// The app's stand-in: listens on TARVE_DEV_HOT, keeps what it hears, answers and shows a frame.
const fake = join(root, "app.mjs");
writeFileSync(fake, [
  'import { createServer } from "node:net";',
  'import { appendFileSync, writeFileSync } from "node:fs";',
  'const [heard, ready] = process.argv.slice(2);',
  'createServer(socket => { let buffer = ""; socket.setEncoding("utf8").on("data", chunk => { buffer += chunk; const lines = buffer.split("\\n"); buffer = lines.pop();',
  '  for (const line of lines) { appendFileSync(heard, line + "\\n"); const { id } = JSON.parse(line); socket.write(JSON.stringify({ id, ok: true }) + "\\n"); setTimeout(() => socket.write(JSON.stringify({ frame: id }) + "\\n"), 5); } }); })',
  '  .listen(process.env.TARVE_DEV_HOT, () => writeFileSync(ready, "1"));',
].join("\n"));
const logs = [], errors = [];
const hot = rustHot(manifest, "tarve", { rustc: [process.execPath, rustc], log: line => logs.push(line), error: line => errors.push(line) });
hot.message({ reason: "compiler-artifact", target: { name: "tarve_macros", kind: ["proc-macro"], src_path: "" }, filenames: [join(root, "tarve_macros.dll")] });
let builds = 0, started = [];
let finishBuild;
const steps = hot.steps({
  build: () => { builds++; return new Promise(done => { finishBuild = () => done(join(root, "app.exe")); }); },
  inputs: () => ({ files: new Set([source, manifest].map(file => process.platform === "win32" ? file.toLowerCase() : file)), roots: [root] }),
  start: (_executable, env) => {
    const heard = join(root, "heard-" + (started.length + 1)), ready = heard + ".ready";
    const child = spawn(process.execPath, [fake, heard, ready], { env: { ...process.env, ...env }, stdio: "inherit" });
    started.push({ heard, ready, child, env });
    return child;
  },
});
const build = async (during) => { const done = steps.build(); await pause(20); during?.(); finishBuild(); steps.inputs(await done); };
const request = () => {};
await pause(30);
await build();
steps.start("app.exe", {});
const first = started[0];
await wait(() => existsSync(first.ready), "the app listens");
check(first.env.TARVE_DEV_HOT && first.env.TARVE_DEV_STATE, "the app gets its pipe and its window's file");
await pause(30);

write('<div>"Bye"</div>');
check(await steps.hot(request) === true, "a view's edit is taken without a build: " + logs.join(" | "));
const heard = () => existsSync(first.heard) ? readFileSync(first.heard, "utf8").trim().split("\n").map(line => JSON.parse(line)) : [];
check(heard().length === 1, "the app heard the edit");
const [view] = heard()[0].views;
check(view.file === realpathSync.native(source) && view.line === 2 && view.column === 16, "the view is named by its file, line and column: " + JSON.stringify(view));
check(JSON.stringify(view.result.slots) === '[[0,"Bye"]]', "with the new text");
await wait(() => logs.some(line => line.includes("on screen")), "the frame with the edit is reported: " + logs.join(" | "));
check(builds === 1, "no build");

write('<<div>"Bye"</div>');
check(await steps.hot(request) === true, "a syntax error in a view needs no build to report");
check(errors.some(line => line.includes("src") && line.includes("expected a tag name")) && errors.some(line => line.includes("keeps running")), "the error is printed: " + errors.join(" | "));
check(heard().length === 1 && started[0].child.exitCode === null, "the app stays as it was");

writeFileSync(source, readFileSync(source, "utf8").replace("fn main() {", "fn main() { let _x = 1;"));
check(await steps.hot(request) === false, "code outside the markup rebuilds");
check(logs.some(line => line.includes("code outside the markup")), "and says why");

await build(() => write('<div>"During"</div>'));
check(await steps.hot(request) === false, "an edit saved while a build ran rebuilds");
check(logs.some(line => line.includes("while the app was building")), "and says why: " + logs.join(" | "));
check(heard().length === 1, "the app heard nothing of it");

for (const run of started) run.child.kill();
hot.close();
console.log("ok");
`;

test("tarve dev with hot reload: under Bun on the source, under Node.js on its bundle", async () => {
  const script = join(root, "scenario.mjs");
  writeFileSync(script, scenario);
  const runs: [string, string, string][] = [[process.execPath, join(import.meta.dirname, "rust-hot.ts"), join(root, "bun")]];
  const node = Bun.which("node");
  if (node) {
    const bundle = await Bun.build({ entrypoints: [join(import.meta.dirname, "rust-hot.ts")], target: "node", format: "esm", outdir: join(root, "bundle"), naming: "[name].mjs" });
    expect(bundle.success).toBe(true);
    runs.push([node, bundle.outputs[0]!.path, join(root, "node")]);
  }
  for (const [runtime, module, folder] of runs) {
    mkdirSync(folder, { recursive: true });
    const run = spawnSync(runtime, [script, module, folder], { encoding: "utf8", timeout: 60_000 });
    expect(`${run.stdout}${run.stderr}`.trim()).toBe("ok");
  }
}, 120_000);
