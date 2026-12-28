// Turns each fixture source (rust/parity/fixtures/**.tsx, one per element or component) into a TSX
// module (rust/parity/generated/**) and a Rust module (rust/parity/src/fixtures/*.rs) from the same
// markup, adds the prop sweep of its surface, and checks that every element, component and prop of
// rust/parity/inventory.json is covered (or says why not).
//   bun rust/parity/generate.ts            write the generated modules and coverage.json
//   bun rust/parity/generate.ts --check    fail when they are stale or coverage has a gap
import { existsSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { pathToFileURL } from "node:url";
import type { Inventory, PropInfo } from "./inventory";
import type { Fixture } from "./lib/fixture";
import { stableJson } from "./lib/json";
import { PARITY, ROOT, ensureDir, openProject } from "./lib/project";
import { RustEmitter, rustString } from "./lib/rust-emit";
import { attributeValue, classOf, mutate, parseValue, printValue, rustBinding, rustPhases, rustValue, STYLE_TYPES, tsBinding, tsPhases, vary, type Val, type ValueClass } from "./lib/reactive";
import { classFamilies, MATRIX_LEFT_OUT, styleEntries, type TypedKey } from "./lib/matrix";
import { PLAN_HANDLERS } from "./lib/events";
import { ROWS, ROWS_IMPORTS, ROWS_RECORD } from "./lib/rows";
import { samplesFor, type Sample } from "./lib/samples";
import { styleKeyOf } from "./lib/style-keys";
import { requireTarveJsx } from "./lib/jsx-check";

await requireTarveJsx();
const check = process.argv.includes("--check");
const FIXTURES = join(PARITY, "fixtures");
const TS_OUT = join(PARITY, "generated");
const RS_OUT = join(PARITY, "src", "fixtures");
const RS_REACTIVE = join(PARITY, "src", "reactive");
const TS_MATRIX = join(TS_OUT, "matrix");
const RS_MATRIX = join(PARITY, "src", "matrix");
const RS_MATRIX_REACTIVE = join(PARITY, "src", "matrix_reactive");
const TS_EVENTS = join(TS_OUT, "events");
const RS_EVENTS = join(PARITY, "src", "events");
const HELPERS = join(FIXTURES, "helpers.tsx");
/** The surfaces whose matrix entries are bound to a phase signal too. */
const MATRIX_REACTIVE = new Set(["div", "p", "span", "button", "input", "img", "Modal", "Select"]);
const CLASSES = classFamilies();
/** The props the reactive check binds: values, not handlers, children, keys or refs. */
const REACTIVE_KINDS = new Set(["value", "aria", "style"]);
/**
 * A reactive case: one prop A -> B, one prop absent -> A, a style pair (a prop and a reactive
 * `style`), or children (a list prop's items, or the target's children, changed after mount).
 */
type ReactiveKind = "prop" | "absent" | "pair" | "children";
interface ReactiveModule {
  /** The base as TSX with `{...extra}` and as Rust with `$($extra)*`, in its window. */
  ts: string;
  rust: string;
  /** The base with its target's children given (`children` in TSX, `$($c)*` in Rust). */
  kids?: { ts: string; rust: string };
  /**
   * `group` is the Rust function holding the case, compiled unless TARVE_PARITY_REACTIVE_SKIP names
   * one of `needs` (the props it binds); `steps` the phases it goes through; `call` the base it
   * gives `ts` to (`inst` attributes, `kids` children).
   */
  cases: { name: string; group: string; needs: string[]; steps: number[]; kind: ReactiveKind; absent: boolean; call?: "kids"; ts: string; rust: string; fresh?: string }[];
  records: Map<string, { name: string; declaration: string }>;
}

const inventory: Inventory = JSON.parse(readFileSync(join(PARITY, "inventory.json"), "utf8"));
const sources = walk(FIXTURES).filter(file => file.endsWith(".tsx") && file !== HELPERS).sort();

function walk(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap(entry => entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]);
}
const rel = (file: string) => relative(ROOT, file).replaceAll("\\", "/");
const snake = (name: string) => name.replace(/([a-z0-9])([A-Z])/g, "$1_$2").replace(/[^A-Za-z0-9]+/g, "_").toLowerCase().replace(/^_|_$/g, "");

const { api, ast, checker, project, sourceFile, close } = await openProject([...sources, HELPERS]);
const K = ast.SyntaxKind as unknown as Record<string, number>;
const is = (node: any, ...kinds: string[]) => kinds.some(kind => node?.kind === K[kind]);
/** The handlers every element-backed tag takes in Rust (its shared setters are the intrinsic div's), with their parameter counts. */
const sharedHandlers = new Map(Object.entries(inventory.elements.div!.props).filter(([, p]) => p.kind === "event").map(([name, p]) => [name, p.signature!.params.length]));
/** Components generic in Rust (`pub fn Slider<N: SliderNumber>(…)`), with their type parameter count. */
const rustGenerics = new Map<string, number>();
/** Each Rust component's source, by name (what `rustPayload` reads). */
const rustSourceOf = new Map<string, string>();
for (const file of walk(join(ROOT, "rust", "tarve", "src")).filter(file => file.endsWith(".rs")).sort()) {
  const text = readFileSync(file, "utf8");
  for (const match of text.matchAll(/pub fn ([A-Z]\w*)<([^>]*)>\(/g)) rustGenerics.set(match[1]!, match[2]!.split(",").length);
  for (const match of text.matchAll(/pub fn ([A-Z]\w*)[<(]/g)) rustSourceOf.set(match[1]!, text);
}
/**
 * The payload type of a Rust component's handler, as its props declare it (`on_index_change:
 * Option<Callback<f64>>`) or its setter takes it (`pub fn onValueChange(self, f: impl FnMut(N))`).
 */
const rustPayload = (surface: string, handler: string) => {
  const text = rustSourceOf.get(surface) ?? "";
  return new RegExp(`\\b${snake(handler)}: Option<Callback<(.+?)>>,?\\r?\\n`).exec(text)?.[1] ?? new RegExp(`pub fn ${handler}\\(self, (?:mut )?\\w+: impl Fn(?:Mut)?\\((.+?)\\)`).exec(text)?.[1];
};
/** The props whose object literal `view!` writes as a map, its keys data: tarve-macros' own list. */
const MAP_PROPS = new Set(JSON.parse(`[${/MAP_PROPS: \[&str; \d+\] = \[([^\]]*)\]/.exec(readFileSync(join(ROOT, "rust", "tarve-macros", "src", "object.rs"), "utf8"))![1]}]`) as string[]);
const env = { ast, api, checker, functions: new Set(Object.keys(inventory.functions)), classes: new Set(Object.keys(inventory.classes)), sharedHandlers, rustGenerics };

/** (surface, prop) → where it is covered. */
const covered = new Map<string, Map<string, Set<string>>>();
function cover(surface: string, prop: string, how: string): void {
  let props = covered.get(surface);
  if (!props) covered.set(surface, props = new Map());
  let hows = props.get(prop);
  if (!hows) props.set(prop, hows = new Set());
  hows.add(how);
}
function surfaceOf(tag: string): string | undefined {
  if (/^[a-z]/.test(tag)) return inventory.elements[tag] ? tag : undefined;
  return inventory.components[tag] ? tag : undefined;
}
/** Records the props each element and component in `node` is given. */
function collect(node: any, how: string, source: any): void {
  if (is(node, "JsxElement", "JsxSelfClosingElement")) {
    const open = is(node, "JsxElement") ? node.openingElement : node;
    const surface = surfaceOf(open.tagName.getText(source));
    if (surface) {
      for (const attr of open.attributes.properties) if (is(attr, "JsxAttribute")) cover(surface, attr.name.getText(source), how);
      if (is(node, "JsxElement") && node.children.some((child: any) => !is(child, "JsxText") || !child.containsOnlyTriviaWhiteSpaces)) cover(surface, "children", how);
    }
  }
  node.forEachChild((child: any) => collect(child, how, source));
}

function unparen(node: any): any {
  while (is(node, "ParenthesizedExpression")) node = node.expression;
  return node;
}
const isJsx = (node: any) => is(node, "JsxElement", "JsxSelfClosingElement", "JsxFragment");
const tagOf = (node: any, source: any) => is(node, "JsxElement") ? node.openingElement.tagName.getText(source) : is(node, "JsxSelfClosingElement") ? node.tagName.getText(source) : undefined;

/**
 * `instances`: a sweep's labels, one per child of its window after the target (compare.ts reports
 * each). `parts`: a matrix sweep's instances as TSX, and its window around `children`.
 */
interface Emitted { name: string; fn: string; ts: { setup: string; markup: string }; rust: { setup: string[]; markup: string }; steps: unknown[]; viewport?: unknown; instances?: string[]; parts?: { ts: string[]; window: string }; events?: true }

function windowed(name: string, markup: any, source: any, tsMarkup: string, rustMarkup: string): { ts: string; rust: string } {
  if (tagOf(markup, source) === "Window") return { ts: tsMarkup, rust: rustMarkup };
  const tsInner = isJsx(markup) ? tsMarkup : `{${tsMarkup}}`;
  const rustInner = isJsx(markup) ? rustMarkup : `{${rustMarkup}}`;
  return {
    ts: `<Window title={${JSON.stringify(name)}} width={800} height={600}>\n${tsInner}\n</Window>`,
    rust: `<Window title=${rustString(name)} width={800} height={600}>\n${rustInner}\n</Window>`,
  };
}

/** An event check module's scenario functions and table: each left out when TARVE_PARITY_EVENTS_SKIP names it. */
function eventsModule(list: Emitted[]): string {
  const gate = (s: Emitted) => `#[cfg(not(tarve_events_skip = ${JSON.stringify(s.name)}))]`;
  const fns = list.map(s => `/// ${s.name}\n${gate(s)}\npub fn ${s.fn}() -> impl View {\n${s.rust.setup.map(line => `    ${line}\n`).join("")}    view! {\n${s.rust.markup}\n    }\n}\n`).join("\n");
  const table = list.map(s => `    ${gate(s)}\n    Scenario { name: ${rustString(s.name)}, mount: |viewport| mount(${s.fn}, viewport) },`).join("\n");
  return `${fns}\npub static SCENARIOS: &[Scenario] = &[\n${table}\n];\n`;
}

/** A scenario's setup statements and markup, from its render arrow. */
function split(arrow: any, source: any): { setup: any[]; markup: any } {
  if (!is(arrow, "ArrowFunction")) throw new Error(`${source.fileName}: a scenario's render is an arrow function`);
  if (!is(arrow.body, "Block")) return { setup: [], markup: unparen(arrow.body) };
  const statements = [...arrow.body.statements];
  const last = statements.pop();
  if (!is(last, "ReturnStatement") || !last.expression) throw new Error(`${source.fileName}: a block render ends with \`return markup\``);
  return { setup: statements, markup: unparen(last.expression) };
}

function findTarget(node: any, surface: string, source: any): any {
  if (tagOf(node, source) === surface) return node;
  let found: any;
  node.forEachChild((child: any) => { if (!found) found = findTarget(child, surface, source); });
  return found;
}

const outputs = new Map<string, string>();
const coreImports = new Set<string>();
const missingSurfaces: string[] = [];
const uncoveredReasons = new Map<string, Record<string, string>>();
const registry: { fixture: string; module: string; scenarios: string[]; source: string; tsFile: string }[] = [];
let scenarioCount = 0, sweepInstances = 0;
const reactiveRegistry: { fixture?: string; module: string; tsFile: string }[] = [];
/** `Surface.prop` → why the reactive check has no case for it. */
const reactiveUnchecked: Record<string, string> = {};
const reactiveCounts: Record<ReactiveKind, number> = { prop: 0, absent: 0, pair: 0, children: 0 };
const seenSurfaces = new Set<string>();
const matrixRegistry: { fixture: string; module: string; tsFile: string }[] = [];
const matrixReactiveRegistry: { fixture: string; module: string; tsFile: string }[] = [];
const matrixCounts = { style: 0, class: 0, reactive: 0 };
/** Surface → the names of its TSX style type the matrix has no value for. */
const matrixUntyped: Record<string, string[]> = {};
const eventsRegistry: { fixture: string; module: string; tsFile: string }[] = [];
/** Surfaces whose target keeps its optional `id` in the event check, with why. */
const EVENTS_KEEP_ID: Record<string, string> = {
  VirtualList: "TSX's VirtualList without a height needs an id to remember its measured height (packages/core/src/virtual-list.ts:607)",
};
const eventsCounts = { uncontrolled: 0, controlled: 0, bound: 0 };
/** `Surface.prop` → why the event check's controlled pass leaves it as the base gives it. */
const eventsUnbound: Record<string, string> = {};

for (const file of sources) {
  const fixture = (await import(pathToFileURL(file).href)).default as Fixture;
  if (!fixture?.surface) throw new Error(`${rel(file)}: export default fixture("<surface>", { … })`);
  const surface = fixture.surface;
  const info = inventory.elements[surface] ?? inventory.components[surface];
  if (!info) throw new Error(`${rel(file)}: ${surface} is neither an element nor a component of the inventory`);
  if (seenSurfaces.has(surface)) throw new Error(`${rel(file)}: a second fixture for ${surface}`);
  seenSurfaces.add(surface);
  if (fixture.uncovered) uncoveredReasons.set(surface, fixture.uncovered);
  const source = sourceFile(file);
  const exported = source.statements.find((s: any) => is(s, "ExportAssignment"));
  const call = exported && unparen(exported.expression);
  const spec = call && is(call, "CallExpression") && call.arguments[1];
  if (!spec || !is(spec, "ObjectLiteralExpression")) throw new Error(`${rel(file)}: export default fixture("${surface}", { … })`);
  const member = (object: any, name: string) => object.properties.find((p: any) => is(p, "PropertyAssignment") && p.name.getText(source) === name)?.initializer;

  // Imports the TSX module needs: the source's own from @tarve/core, and helpers.
  const imports = new Set<string>(["Window", "Text", "createRef", "signal"]);
  let usesHelpers = false;
  for (const statement of source.statements) {
    if (!is(statement, "ImportDeclaration")) continue;
    const from = statement.moduleSpecifier.text as string;
    const names = statement.importClause?.namedBindings?.elements?.map((e: any) => e.getText(source)) ?? [];
    if (from === "@tarve/core") names.forEach((n: string) => imports.add(n));
    else if (from === "../helpers" || from === "./helpers") usesHelpers = true;
    else if (!from.endsWith("lib/fixture")) throw new Error(`${rel(file)}: imports only @tarve/core, ../helpers and ../../lib/fixture`);
  }

  for (const sample of Object.values(fixture.sweep?.samples ?? {})) {
    if (typeof sample === "object") for (const match of sample.markup.matchAll(/<([A-Z][A-Za-z0-9]*)/g)) imports.add(match[1]!);
  }

  const scenarios: Emitted[] = [];
  const records = new Map<string, { name: string; declaration: string }>();
  const kind = file.includes(`${join(FIXTURES, "elements")}`) ? "element" : "component";
  const prefix = `${kind}_${snake(surface)}`;
  const scenariosNode = member(spec, "scenarios");
  if (!scenariosNode || !is(scenariosNode, "ObjectLiteralExpression")) throw new Error(`${rel(file)}: scenarios: { … }`);
  for (const prop of scenariosNode.properties) {
    const key = prop.name.getText(source).replace(/^["']|["']$/g, "");
    const value = fixture.scenarios[key];
    const arrow = is(prop.initializer, "ObjectLiteralExpression") ? member(prop.initializer, "render") : prop.initializer;
    const { setup, markup } = split(arrow, source);
    const name = `${surface}/${key}`;
    const emitter = new RustEmitter({ ...env, source, records });
    const rustSetup = setup.map((s: any) => emitter.statement(s));
    const rustMarkup = emitter.markup(markup);
    const wrapped = windowed(name, markup, source, markup.getText(source), rustMarkup);
    collect(markup, "scenario", source);
    const steps = typeof value === "function" ? [] : value?.steps ?? [];
    const viewport = typeof value === "function" ? undefined : value?.viewport;
    scenarios.push({ name, fn: `s_${snake(key)}`, ts: { setup: setup.map((s: any) => s.getText(source)).join("\n    "), markup: wrapped.ts }, rust: { setup: rustSetup, markup: wrapped.rust }, steps, viewport });
  }

  // The sweep: the base once per prop (and per value of a union), that prop added.
  let reactive: ReactiveModule | undefined;
  /** The matrix's scenarios, and the function of each instance (`view`: a whole scenario's). */
  let matrix: { scenarios: Emitted[]; fns: { label: string; rust: string; view: boolean; leftOut: string }[] } | undefined;
  let matrixReactive: ReactiveModule | undefined;
  /** The event check's passes of the base. */
  const events: Emitted[] = [];
  const baseArrow = member(spec, "base");
  if (baseArrow) {
    const { setup, markup } = split(baseArrow, source);
    if (setup.length) throw new Error(`${rel(file)}: base has no setup`);
    collect(markup, "base", source);
    const target = findTarget(markup, surface, source);
    if (!target) throw new Error(`${rel(file)}: base renders no <${surface}>`);
    const open = is(target, "JsxElement") ? target.openingElement : target;
    const emitter = new RustEmitter({ ...env, source, records });
    const baseAttrs = open.attributes.properties.map((attr: any) => ({ name: attr.name.getText(source), ts: attr.getText(source), rust: emitter.attribute(attr) }));
    const given = new Set(baseAttrs.map((a: { name: string }) => a.name));
    const skip = fixture.sweep?.skip ?? {};
    const perInstance = fixture.sweep?.split || tagOf(markup, source) === "Window";
    const instances: { sample: Sample; ts: string; rust: string }[] = [];
    const markupStart = markup.getStart(source), openStart = open.getStart(source);
    const tag = open.tagName.getText(source);
    const baseId = baseAttrs.find((a: { name: string }) => a.name === "id");
    /** The base's attributes with `prop` set; in one document each instance's id is its own. */
    const attributes = (prop: string, sample?: { ts: string; rust: string }) => {
      const attrs = baseAttrs.filter((a: { name: string }) => a.name !== prop).map((a: { name: string; ts: string; rust: string }) => {
        if (a !== baseId || perInstance) return a;
        const id = `${(open.attributes.properties.find((p: any) => p.name.getText(source) === "id").initializer.text)}-${instances.length}`;
        return { name: "id", ts: `id=${JSON.stringify(id)}`, rust: `id=${rustString(id)}` };
      });
      return sample ? [...attrs, { name: prop, ts: sample.ts, rust: sample.rust }] : attrs;
    };
    /** The base with the target given `attrs` (and `children`), in both languages. */
    const markupWith = (attrs: { name: string; ts: string; rust: string }[], children?: { ts: string; rust: string }) => {
      const openText = children ? `<${tag}${attrs.map(a => " " + a.ts).join("")}>${children.ts}</${tag}>` : `<${tag}${attrs.map(a => " " + a.ts).join("")}${is(open, "JsxSelfClosingElement") ? " />" : ">"}`;
      const ts = source.text.slice(markupStart, openStart) + openText + source.text.slice(open.end, markup.end);
      emitter.override = { node: open, attrs, children: children?.rust };
      try { return { ts, rust: emitter.markup(markup) }; } finally { emitter.override = undefined; }
    };
    const push = (sample: Sample, attrs: { name: string; ts: string; rust: string }[], children?: { ts: string; rust: string }) => instances.push({ sample, ...markupWith(attrs, children) });
    for (const [prop, propInfo] of Object.entries(info.props) as [string, PropInfo][]) {
      if (skip[prop] !== undefined || fixture.uncovered?.[prop] !== undefined) continue;
      const given_ = fixture.sweep?.samples?.[prop];
      // Children for a base written without them: the target opened, a text child (or the given markup) inside.
      if (prop === "children" && is(target, "JsxSelfClosingElement") && /Child/.test(propInfo.type)) {
        const child = typeof given_ === "object" ? { ts: given_.markup, rust: given_.rust ?? given_.markup } : { ts: "<Text>sweep</Text>", rust: `<Text>"sweep"</Text>` };
        push({ label: "children=child", ts: "", rust: "" }, attributes(prop), child);
        cover(surface, prop, "sweep");
        continue;
      }
      const samples = samplesFor(prop, propInfo, given_, sharedHandlers.get(prop)).filter(sample => !(given.has(prop) && baseAttrs.find((a: { name: string; ts: string }) => a.name === prop)?.ts === sample.ts));
      if (samples.length && !given.has(prop)) cover(surface, prop, "sweep");
      for (const sample of samples) {
        if (given.has(prop)) cover(surface, prop, "sweep");
        push(sample, attributes(prop, sample));
      }
    }
    // A composite's literal class takes `view!`'s own path: known classes fold into a static style
    // (with a static style the style's keys win, in the base and in each variant; `class` and
    // `className` joined in that order), and a class it does not know is left for the run time to
    // merge under the style. Each path once, TSX the reference.
    if (kind === "component" && ["class", "className", "style"].every(p => p in info.props && skip[p] === undefined && fixture.uncovered?.[p] === undefined)) {
      const literal = (name: string, value: string) => ({ name, ts: `${name}=${JSON.stringify(value)}`, rust: `${name}=${rustString(value)}` });
      const style = `{ padding: 7, background: "#00ff00", hover: { background: "#0000ff" } }`;
      const styled = { name: "style", ts: `style={${style}}`, rust: `style={${style}}` };
      const known = "p-2 rounded-md bg-zinc-100 text-red-500 hover:bg-blue-500 md:p-4 dark:text-white", unknown = "p-2 sweep-unknown bg-zinc-100";
      const forms: [string, { name: string; ts: string; rust: string }[]][] = [
        ["class+className", [literal("class", "p-2 bg-zinc-100 text-red-500"), literal("className", "p-4 hover:bg-blue-500")]],
        ["class+style", [literal("class", known), styled]],
        ["className+style", [literal("className", known), styled]],
        ["class unknown", [literal("class", unknown)]],
        ["class unknown+style", [literal("class", unknown), styled]],
      ];
      for (const [label, attrs] of forms) {
        const set = new Set(attrs.map(a => a.name));
        push({ label, ts: "", rust: "" }, [...attributes("class").filter(a => !set.has(a.name)), ...attrs]);
      }
    }
    sweepInstances += instances.length;
    const target_ = `<Text id="sweep-target">sweep target</Text>`;
    if (perInstance) {
      instances.forEach((instance, index) => {
        const name = `${surface}/sweep:${instance.sample.label}`;
        const wrapped = tagOf(markup, source) === "Window" ? { ts: instance.ts, rust: instance.rust } : {
          ts: `<Window title={${JSON.stringify(name)}} width={800} height={600}>\n${target_}\n${instance.ts}\n</Window>`,
          rust: `<Window title=${rustString(name)} width={800} height={600}>\n<Text id="sweep-target">"sweep target"</Text>\n${instance.rust}\n</Window>`,
        };
        scenarios.push({ name, fn: `sweep_${index}`, ts: { setup: "", markup: wrapped.ts }, rust: { setup: [], markup: wrapped.rust }, steps: [] });
      });
    } else if (instances.length) {
      const name = `${surface}/sweep`;
      scenarios.push({
        name, fn: "sweep", steps: [], instances: instances.map(i => i.sample.label),
        ts: { setup: "", markup: `<Window title={${JSON.stringify(name)}} width={800} height={600}>\n${target_}\n${instances.map(i => i.ts).join("\n")}\n</Window>` },
        rust: { setup: [], markup: `<Window title=${rustString(name)} width={800} height={600}>\n<Text id="sweep-target">"sweep target"</Text>\n${instances.map(i => i.rust).join("\n")}\n</Window>` },
      });
    }

    // The reactive check: each value prop of the base bound to a phase signal, A then B (and, where
    // the prop may be left out, absent then A). Rust only: the case mounts at A, sets B and must
    // equal a fresh mount at B (rust/parity/tests/reactive.rs); TSX runs the same cases to tell
    // the props it ignores after mount itself (rust/parity/reactive.tsx). Then the style pairs:
    // each prop that writes a style key (as TSX renders it, lib/style-keys.ts), static and then
    // reactive, with a reactive `style` that leaves the key, sets it and leaves it again; and
    // `class` with a reactive `style`. Then the children: a list prop's items, and the target's
    // children, added, removed and reordered after mount. Every phase of a case must equal a fresh
    // mount at it.
    const records_ = new Map<string, { name: string; declaration: string }>();
    const rEmitter = new RustEmitter({ ...env, source, records: records_ });
    const tagPath = rEmitter.tagPath(open);
    const windowed_ = (ts: string, rust: string) => tagOf(markup, source) === "Window" ? { ts, rust } : {
      ts: `<Window title={${JSON.stringify(`${surface} reactive`)}} width={800} height={600}>\n${target_}\n${ts}\n</Window>`,
      rust: `<Window title=${rustString(`${surface} reactive`)} width={800} height={600}>\n<Text id="sweep-target">"sweep target"</Text>\n${rust}\n</Window>`,
    };
    const rustMarkup = (attrs: { name: string; ts: string; rust: string }[], leftOut?: string) => {
      rEmitter.override = { node: open, attrs, leftOut };
      const out = rEmitter.markup(markup);
      rEmitter.override = undefined;
      return windowed_("", out).rust;
    };
    /** The base's Rust view with these attributes (`prop={…}` by prop): `inst!` when the base gives none of them. */
    const viewWith = (attrs: Map<string, string>) => {
      if (!baseAttrs.some((a: { name: string }) => attrs.has(a.name))) return `inst!(${[...attrs.values()].join(" ")})`;
      const replaced = baseAttrs.map((a: { name: string }) => attrs.has(a.name) ? { ...a, rust: attrs.get(a.name)! } : a);
      const added = [...attrs].filter(([name]) => !baseAttrs.some((a: { name: string }) => a.name === name)).map(([name, rust]) => ({ name, ts: "", rust }));
      return rustMarkup([...replaced, ...added]);
    };
    const tsOpen = `<${tag}${baseAttrs.map((a: { ts: string }) => " " + a.ts).join("")} {...extra}${is(open, "JsxSelfClosingElement") ? " />" : ">"}`;
    reactive = {
      ts: windowed_(source.text.slice(markupStart, openStart) + tsOpen + source.text.slice(open.end, markup.end), "").ts,
      rust: rustMarkup([...baseAttrs, { name: "", ts: "", rust: "$($extra)*" }]),
      cases: [], records: records_,
    };
    type Value = { ts: Val; rust: Val; cls: ValueClass };
    /** Whether `prop`'s type takes an array of any length (a fixed tuple, `Vec3`, does not). */
    const takesList = (prop: string) => {
      const attributes = checker.getContextualType(open.attributes);
      const symbol = attributes && checker.getPropertyOfType(attributes, prop);
      if (!symbol) throw new Error(`${surface}: the checker gives no type for ${prop}`);
      const type = checker.getNonNullableType(checker.getTypeOfSymbol(symbol));
      return (type.isUnionType() ? type.getTypes() : [type]).some((member: any) => checker.isArrayType(member) && !checker.isTupleType(member));
    };
    /** `prop` given `values[phase]` in each phase: as written when they are one value, else bound. */
    const phased = (prop: string, values: Value[]) => {
      const a = values[0]!;
      if (values.every(v => printValue(v.ts) === printValue(a.ts))) return { ts: printValue(a.ts), rust: `${prop}={${rustValue(prop, a.cls, a.rust, tagPath)}}` };
      return { ts: tsPhases(values.map(v => v.ts)), rust: `${prop}={${rustPhases(prop, a.cls, values.map(v => v.rust), tagPath)}}` };
    };
    /** A case giving each prop its value in each phase, through `steps`. */
    const addPhased = (kind: ReactiveKind, name: string, group: string, needs: string[], steps: number[], props: [string, Value[]][]) => {
      const bound = props.map(([prop, values]) => [prop, phased(prop, values)] as const);
      reactive!.cases.push({
        name, group, needs, steps, kind, absent: false,
        ts: `{ ${bound.map(([prop, b]) => `${JSON.stringify(prop)}: ${b.ts}`).join(", ")} }`,
        rust: viewWith(new Map(bound.map(([prop, b]) => [prop, b.rust]))),
      });
    };
    // The style the pairs bind: one key the props do not write, then that key and the prop's.
    const pairsStyle = !("style" in info.props) || skip.style !== undefined || fixture.uncovered?.style !== undefined ? undefined : `${surface}.style`;
    const styleOf = (members: { name: string; value: Val }[]): Val => ({ k: "obj", members: members.map(m => ({ ...m, quoted: false })) });
    const asStyle = (ts: Val, rust: Val): Value => ({ ts, rust, cls: "style" });
    let baseTree: unknown;
    for (const [prop, propInfo] of Object.entries(info.props) as [string, PropInfo][]) {
      if (!REACTIVE_KINDS.has(propInfo.kind) || prop === "children") continue;
      const key = `${surface}.${prop}`;
      const reason = skip[prop] ?? fixture.uncovered?.[prop];
      if (reason !== undefined) { reactiveUnchecked[key] = `not in the sweep: ${reason}`; continue; }
      const baseAttr = baseAttrs.find((a: { name: string }) => a.name === prop);
      const values: Value[] = [];
      for (const written of [...baseAttr ? [baseAttr] : [], ...samplesFor(prop, propInfo, fixture.sweep?.samples?.[prop], sharedHandlers.get(prop))]) {
        const ts = parseValue(attributeValue(written.ts)), rust = parseValue(attributeValue(written.rust));
        if (values.some(v => printValue(v.ts) === printValue(ts))) continue;
        if (rust.k === "raw" && /^(move\s*)?\|/.test(rust.text)) continue;
        values.push({ ts, rust, cls: classOf(prop, rust, prop === "style" || STYLE_TYPES.has(propInfo.type), MAP_PROPS.has(prop)) });
      }
      if (!values.length) { reactiveUnchecked[key] = "no value to give it (a function, or a type with no sample)"; continue; }
      const pairs: [Value, Value][] = [];
      for (const cls of new Set(values.map(v => v.cls))) {
        const group = values.filter(v => v.cls === cls);
        // Each value in one case: v0 -> v1, v2 -> v3, …, the last odd one out -> v0.
        if (group.length > 1) for (let i = 0; i < group.length; i += 2) pairs.push([group[i]!, group[i + 1] ?? group[0]!]);
        else {
          const ts = mutate(group[0]!.ts, "ts"), rust = mutate(group[0]!.rust, "rust");
          if (ts && rust) pairs.push([group[0]!, { ts, rust, cls }]);
        }
      }
      const add = (a: Value, b: Value | undefined) => {
        const name = `${surface}.${prop}: ${b ? `${printValue(a.ts)} -> ${printValue(b.ts)}` : `absent -> ${printValue(a.ts)}`}`;
        const attr = `${prop}={${rustBinding(prop, a.cls, a.rust, b?.rust, tagPath)}}`;
        const view = viewWith(new Map([[prop, attr]]));
        const fresh = !b && baseAttr ? rustMarkup(baseAttrs.filter((x: { name: string }) => x.name !== prop), prop) : undefined;
        reactive!.cases.push({ name, group: key, needs: [key], steps: [0, 1, 0], kind: b ? "prop" : "absent", absent: !b, ts: `{ ${JSON.stringify(prop)}: ${tsBinding(a.ts, b?.ts)} }`, rust: view, fresh });
      };
      for (const [a, b] of pairs) add(a, b);
      if (!propInfo.required) add(values[0]!, undefined);
      if (!pairs.length && propInfo.required) reactiveUnchecked[key] = "required, and its one value has no second value of its shape";

      // A list prop: its items reordered, one removed and added back after mount (three at least:
      // the given ones, then others told apart from the first, `vary`). A list is what the prop's
      // type lets grow and shrink: an array, not a fixed tuple (a Vec3 is one value).
      const list = takesList(prop) ? values.find(v => (v.cls === "list" || v.cls === "scalar") && v.ts.k === "arr" && v.rust.k === "arr" && v.ts.items.length > 0) : undefined;
      if (list && list.ts.k === "arr" && list.rust.k === "arr") {
        const tsItems = [...list.ts.items], rustItems = [...list.rust.items];
        for (let n = tsItems.length; n < 3; n++) { tsItems.push(vary(tsItems[0]!, n)); rustItems.push(vary(rustItems[0]!, n)); }
        const rest = Array.from({ length: tsItems.length - 3 }, (_, i) => i + 3);
        const phase = (at: number[]): Value => ({ ...list, ts: { k: "arr", items: [...at, ...rest].map(i => tsItems[i]!) }, rust: { k: "arr", items: [...at, ...rest].map(i => rustItems[i]!) } });
        const orders = [[0, 1, 2], [2, 0], [1, 2, 0]];
        const shown = [...orders, orders[0]!].map(at => `[${[...at, ...rest].map(i => i + 1).join(", ")}]`).join(" -> ");
        addPhased("children", `${key} items: ${shown}`, key, [key], [0, 1, 2, 0], [[prop, orders.map(phase)]]);
      }

      if (!pairsStyle || propInfo.kind !== "value" || prop === "style" || prop === "className") continue;
      const zIndex = { name: "zIndex", value: { k: "num", text: "2" } as Val };
      if (prop === "class") {
        // The sweep's class sample: its `p-2` writes `padding`, which the style sets to 3 in phase 1.
        const sample = values.find(v => v.ts.k === "str" && v.ts.text.split(/[\s"]/).includes("p-2"));
        if (!sample) continue;
        const padding = { name: "padding", value: { k: "num", text: "3" } as Val };
        const s0 = styleOf([zIndex]), s1 = styleOf([zIndex, padding]);
        addPhased("pair", `${key} + style: ${printValue(sample.ts)} static, style ${printValue(s0)} -> ${printValue(s1)} -> ${printValue(s0)}`, `${key}+style`, [pairsStyle], [0, 1, 0],
          [[prop, [sample, sample]], ["style", [asStyle(s0, s0), asStyle(s1, s1)]]]);
        continue;
      }
      // A prop writing a style key: two of its values (scalars) land on one key as they are.
      const scalars = values.filter(v => v.cls === "scalar" && (v.ts.k === "num" || v.ts.k === "str"));
      if (scalars.length === 1 && scalars[0]!.ts.k === "num") scalars.push({ ...scalars[0]!, ts: mutate(scalars[0]!.ts, "ts")!, rust: mutate(scalars[0]!.rust, "rust")! });
      if (scalars.length < 2) continue;
      const tried = scalars.slice(0, 4);
      const live = tried.map(v => { try { return v.ts.k === "num" ? Number(v.ts.text) : JSON.parse(v.ts.text); } catch { return Symbol("not a literal"); } });
      baseTree ??= fixture.base!();
      const found = styleKeyOf(baseTree, surface, prop, live);
      if (!found) continue;
      const [a, b, third] = found.passing.map(index => tried[index]!);
      // The style's value for the key: one neither of the prop's values is (a third that lands, or one more).
      const c = third ?? (a!.ts.k === "num" ? (() => { const text = String(Math.max(Number(a!.ts.text), Number(b!.ts.text)) + 1); return { ...a!, ts: { k: "num", text } as Val, rust: { k: "num", text } as Val }; })() : b!);
      const other = found.key === "zIndex" ? { name: "opacity", value: { k: "num", text: "0.5" } as Val } : zIndex;
      const s0 = asStyle(styleOf([other]), styleOf([other]));
      const s1 = asStyle(styleOf([other, { name: found.key, value: c.ts }]), styleOf([other, { name: found.key, value: c.rust }]));
      const show = (list: Value[]) => list.map(v => printValue(v.ts)).join(" -> ");
      addPhased("pair", `${key} + style (${found.key}): ${printValue(a!.ts)} static, style ${show([s0, s1, s0])}`, `${key}+style`, [pairsStyle], [0, 1, 0],
        [[prop, [a!, a!]], ["style", [s0, s1]]]);
      const p = [a!, a!, b!, b!, a!], s = [s0, s1, s1, s0, s0];
      addPhased("pair", `${key} + style (${found.key}): ${show(p)}, style ${show(s)}`, `${key}+style reactive`, [key, pairsStyle], [0, 1, 2, 3, 4],
        [[prop, p], ["style", s]]);
    }

    // The target's children added, removed and reordered after mount: by a closure, `<For>`,
    // `<Show>` and in Fragments. Each item is the base's first child element with an id (and a
    // key) of its own, or a Text. TSX has no `For` and `Show`: its cases map and test instead.
    const childrenInfo = info.props.children as PropInfo | undefined;
    const childrenReason = skip.children ?? fixture.uncovered?.children;
    const childKey = `${surface}.children`;
    if (childrenInfo && childrenReason !== undefined) reactiveUnchecked[childKey] = `not in the sweep: ${childrenReason}`;
    else if (childrenInfo && !/Child|VNode/.test(childrenInfo.type)) reactiveUnchecked[childKey] = `children of type ${childrenInfo.type}, not markup`;
    else if (childrenInfo) {
      // The base's first child element, else the first one a scenario gives the surface written out
      // (no `{…}`: nothing of the scenario's setup).
      const firstChild = (node: any) => is(node, "JsxElement") ? node.children.find((c: any) => is(c, "JsxElement", "JsxSelfClosingElement")) : undefined;
      let template = firstChild(target);
      const look = (node: any): void => {
        if (template) return;
        const child = tagOf(node, source) === tag ? firstChild(node) : undefined;
        if (child && !child.getText(source).includes("{")) template = child;
        else node.forEachChild(look);
      };
      look(source);
      const childOpen = template && (is(template, "JsxElement") ? template.openingElement : template);
      // A `value` the item is told apart by (an option's) is its own too.
      const ownValue = childOpen?.attributes.properties.some((a: any) => is(a, "JsxAttribute") && a.name.getText(source) === "value" && is(a.initializer, "StringLiteral"));
      const others = childOpen ? childOpen.attributes.properties.filter((a: any) => !is(a, "JsxAttribute") || !["key", "id", ...ownValue ? ["value"] : []].includes(a.name.getText(source))) : [];
      const childTag = childOpen?.tagName.getText(source);
      const tsItem = (i: string, keyed = true) => {
        const ids = `${keyed ? ` key={${i}}` : ""} id={\`item-\${${i}}\`}${ownValue ? ` value={\`item-\${${i}}\`}` : ""}`;
        if (!template) return `<Text${ids}>item {${i}}</Text>`;
        const attrs = others.map((a: any) => " " + a.getText(source)).join("");
        return is(template, "JsxSelfClosingElement") ? `<${childTag}${ids}${attrs} />` : `<${childTag}${ids}${attrs}>${source.text.slice(childOpen.end, template.closingElement.getStart(source))}</${childTag}>`;
      };
      const rustItem = (i: string, keyed = true) => {
        const ids = [...keyed ? [{ name: "key", ts: "", rust: `key={${i}}` }] : [], { name: "id", ts: "", rust: `id={format!("item-{}", ${i})}` },
          ...ownValue ? [{ name: "value", ts: "", rust: `value={format!("item-{}", ${i})}` }] : []];
        if (!template) return `<Text${ids.map(a => " " + a.rust).join("")}>"item "{${i}}</Text>`;
        rEmitter.override = { node: childOpen, attrs: [...ids, ...others.map((a: any) => ({ name: a.name.getText(source), ts: "", rust: rEmitter.attribute(a) }))] };
        try { return rEmitter.markup(template); } finally { rEmitter.override = undefined; }
      };
      try {
        const tsKids = is(target, "JsxElement")
          ? source.text.slice(markupStart, target.openingElement.end) + "{children}" + source.text.slice(target.closingElement.getStart(source), markup.end)
          : source.text.slice(markupStart, openStart) + `<${tag}${baseAttrs.map((a: { ts: string }) => " " + a.ts).join("")}>{children}</${tag}>` + source.text.slice(open.end, markup.end);
        rEmitter.override = { node: open, attrs: baseAttrs, children: "$($c)*" };
        let rustKids: string;
        try { rustKids = windowed_("", rEmitter.markup(markup)).rust; } finally { rEmitter.override = undefined; }
        reactive!.kids = { ts: windowed_(tsKids, "").ts, rust: rustKids };
        const lists = "[[1, 2, 3], [3, 1], [3, 1, 4, 2]]", rustLists = "[vec![1, 2, 3], vec![3, 1], vec![3, 1, 4, 2]]";
        const kidsCases = [
          { how: "by a closure: [1, 2, 3] -> [3, 1] -> [3, 1, 4, 2] -> [1, 2, 3]", steps: [0, 1, 2, 0],
            ts: `${lists}[p.value]!.map((i: number) => ${tsItem("i")})`,
            rust: `{move || ${rustLists}[__phase.get()].clone().into_iter().map(move |i: i32| ${rustItem("i")})}` },
          { how: "by <For>: [1, 2, 3] -> [3, 1] -> [3, 1, 4, 2] -> [1, 2, 3]", steps: [0, 1, 2, 0],
            ts: `${lists}[p.value]!.map((i: number) => ${tsItem("i", false)})`,
            rust: `<For each={move || ${rustLists}[__phase.get()].clone()} key={|i: &i32| *i}>{move |i: i32| ${rustItem("i", false)}}</For>` },
          { how: "by <Show>: [1, 4 (fallback), 3] -> [1, 2] -> [1, 4 (fallback), 3]", steps: [0, 1, 0],
            ts: `[${tsItem("1")}, p.value === 1 ? ${tsItem("2")} : ${tsItem("4")}, p.value !== 1 && ${tsItem("3")}]`,
            rust: `${rustItem("1")}<Show when={move || __phase.get() == 1} fallback={move || ${rustItem("4")}}>{move || ${rustItem("2")}}</Show><Show when={move || __phase.get() != 1}>{move || ${rustItem("3")}}</Show>` },
          { how: "in Fragments: [1, <>2, 3</>, 5] -> [1, <>3, 4, 2</>, 5] -> [1, <>2, 3</>, 5]", steps: [0, 1, 0],
            ts: `[${tsItem("1")}, <>{p.value === 0 ? <>${tsItem("2")}${tsItem("3")}</> : <>${tsItem("3")}${tsItem("4")}${tsItem("2")}</>}</>, ${tsItem("5")}]`,
            rust: `${rustItem("1")}<>{move || __phase.get() == 0 ? <>${rustItem("2")}${rustItem("3")}</> : <>${rustItem("3")}${rustItem("4")}${rustItem("2")}</>}</>${rustItem("5")}` },
        ];
        for (const c of kidsCases) {
          reactive!.cases.push({ name: `${surface} children ${c.how}`, group: childKey, needs: [childKey], steps: c.steps, kind: "children", absent: false, call: "kids", ts: c.ts, rust: `kids!(${c.rust})` });
        }
      } catch (error) {
        reactiveUnchecked[childKey] = `its children have no mechanical Rust form: ${(error as Error).message}`;
      }
    }

    // The matrix (TARVE_PARITY_MATRIX, src/matrix and generated/matrix): the target given each style
    // key (with its value, lib/matrix.ts) and each class family, one instance each, every one
    // compared on its own; on the representative surfaces, each also bound to a phase signal
    // (unset, set, unset). The base's own style keeps its keys; its classes give way; what it keeps
    // closed is opened.
    const takes = (prop: string) => prop in info.props && skip[prop] === undefined && fixture.uncovered?.[prop] === undefined;
    const classProp = takes("class") ? "class" : takes("className") ? "className" : undefined;
    const typedStyle = (): Map<string, TypedKey> | undefined => {
      const props = checker.getContextualType(open.attributes);
      const symbol = props && checker.getPropertyOfType(props, "style");
      if (!symbol) return undefined;
      const type = checker.getNonNullableType(checker.getTypeOfSymbol(symbol));
      const style = (type.isUnionType() ? type.getTypes() : [type]).find((member: any) => checker.getPropertyOfType(member, "background"));
      if (!style) return undefined;
      return new Map(checker.getPropertiesOfType(style).map((p: any) => {
        const t = checker.getNonNullableType(checker.getTypeOfSymbol(p));
        const parts = t.isUnionType() ? t.getTypes() : [t];
        return [p.name as string, { literals: parts.filter((x: any) => x.isStringLiteralType()).map((x: any) => x.value as string), number: parts.some((x: any) => x.flags & (api.TypeFlags.Number | api.TypeFlags.NumberLiteral)), string: parts.some((x: any) => x.flags & api.TypeFlags.String) }];
      }));
    };
    const styleEntries_ = takes("style") ? styleEntries(typedStyle()) : undefined;
    const baseStyle = baseAttrs.find((a: { name: string }) => a.name === "style");
    const styleBase = (language: "ts" | "rust"): Val => {
      const value: Val = baseStyle ? parseValue(attributeValue(baseStyle[language])) : { k: "obj", members: [] };
      if (value.k !== "obj") throw new Error(`${rel(file)}: the base's style is no object literal; the matrix sets its keys`);
      return value;
    };
    const withKey = (style: Val, key: string, value: string): Val => style.k !== "obj" ? style
      : { k: "obj", members: [...style.members.filter(m => m.name !== key), { name: key, quoted: !/^[A-Za-z_$][\w$]*$/.test(key), value: parseValue(value) }] };
    const offered = [...(styleEntries_?.entries ?? []).map(entry => ({ kind: "style" as const, entry })), ...(classProp ? CLASSES.entries : []).map(entry => ({ kind: "class" as const, entry }))];
    // Instances TSX fails to render, left out on both sides (lib/matrix.ts MATRIX_LEFT_OUT).
    const leftOutHere = MATRIX_LEFT_OUT[surface]?.labels ?? [];
    for (const label of leftOutHere) if (!offered.some(o => o.entry.label === label)) throw new Error(`rust/parity/lib/matrix.ts MATRIX_LEFT_OUT: ${surface} has no matrix instance ${label}`);
    const entries = offered.filter(({ entry }) => !leftOutHere.includes(entry.label));
    if (styleEntries_?.untyped.length) matrixUntyped[surface] = styleEntries_.untyped;
    if (entries.length) {
      // What the base keeps closed (`open={false}`) each instance opens, so that its style shows; an
      // open overlay is a document of its own.
      const closed = baseAttrs.find((a: { name: string; ts: string }) => a.name === "open" && attributeValue(a.ts) === "false");
      const opened = (a: { name: string; ts: string; rust: string }) => a === closed ? { name: "open", ts: "open={true}", rust: "open={true}" } : a;
      const alone = perInstance || !!closed;
      const baseClassless = baseAttrs.filter((a: { name: string }) => a.name !== "class" && a.name !== "className").map(opened);
      const built = entries.map(({ kind, entry }, index) => {
        const id = (a: { name: string; ts: string; rust: string }) => {
          if (a !== baseId || alone) return a;
          const value = `${open.attributes.properties.find((p: any) => p.name?.getText(source) === "id").initializer.text}-m${index}`;
          return { name: "id", ts: `id=${JSON.stringify(value)}`, rust: `id=${rustString(value)}` };
        };
        let attrs: { name: string; ts: string; rust: string }[];
        if (kind === "style") {
          const ts = printValue(withKey(styleBase("ts"), entry.key, entry.value)), rust = printValue(withKey(styleBase("rust"), entry.key, entry.value));
          attrs = [...baseAttrs.filter((a: { name: string }) => a.name !== "style").map(opened).map(id), { name: "style", ts: `style={${ts}}`, rust: `style={${rust}}` }];
        } else {
          attrs = [...baseClassless.map(id), { name: classProp!, ts: `${classProp}=${JSON.stringify(entry.value)}`, rust: `${classProp}=${rustString(entry.value)}` }];
        }
        return { kind, entry, ...markupWith(attrs) };
      });
      const labels = built.map(b => b.entry.label);
      if (new Set(labels).size !== labels.length) throw new Error(`${rel(file)}: two matrix instances with one label`);
      // An instance left out (rust/parity/dump.tsx's for TSX, TARVE_PARITY_MATRIX_SKIP's for Rust) is this text.
      const leftOut = (position?: number) => `<Text id="matrix-left-out${position === undefined ? "" : `-${position}`}">"left out"</Text>`;
      const windowOf = (name: string, ts: string, rust: string) => tagOf(markup, source) === "Window" ? { ts, rust } : {
        ts: `<Window title={${JSON.stringify(name)}} width={800} height={600}>\n${target_}\n${ts}\n</Window>`,
        rust: `<Window title=${rustString(name)} width={800} height={600}>\n<Text id="sweep-target">"sweep target"</Text>\n${rust}\n</Window>`,
      };
      matrix = { scenarios: [], fns: [] };
      if (alone) {
        built.forEach((b, index) => {
          const name = `${surface}/matrix:${b.entry.label}`;
          const wrapped = windowOf(name, b.ts, b.rust);
          const left = tagOf(markup, source) === "Window" ? `<Window title=${rustString(name)} width={800} height={600}>\n${leftOut()}\n</Window>` : windowOf(name, "", leftOut()).rust;
          matrix!.scenarios.push({ name, fn: `m${index}`, ts: { setup: "", markup: wrapped.ts }, rust: { setup: [], markup: "" }, steps: [] });
          matrix!.fns.push({ label: b.entry.label, rust: wrapped.rust, view: true, leftOut: left });
        });
      } else {
        for (const kind of ["style", "class"] as const) {
          const mine = built.map((b, index) => ({ ...b, index })).filter(b => b.kind === kind);
          if (!mine.length) continue;
          const name = `${surface}/matrix:${kind}`;
          matrix.scenarios.push({
            name, fn: `matrix_${kind}`, steps: [], instances: mine.map(b => b.entry.label),
            ts: { setup: "", markup: "" },
            parts: { ts: mine.map(b => b.ts), window: `<Window title={${JSON.stringify(name)}} width={800} height={600} children={[${target_}, ...children]} />` },
            rust: { setup: [], markup: windowOf(name, "", mine.map(b => `{m${b.index}()}`).join("\n")).rust },
          });
          mine.forEach((b, position) => { matrix!.fns[b.index] = { label: b.entry.label, rust: b.rust, view: false, leftOut: leftOut(position) }; });
        }
      }
      matrixCounts.style += built.filter(b => b.kind === "style").length;
      matrixCounts.class += built.filter(b => b.kind === "class").length;

      if (MATRIX_REACTIVE.has(surface)) {
        matrixReactive = { ts: reactive!.ts, rust: reactive!.rust, cases: [], records: records_ };
        const baseClass = classProp && baseAttrs.find((a: { name: string }) => a.name === classProp);
        const opening: [string, string][] = closed ? [["open", "open={true}"]] : [];
        const tsOpening = closed ? `"open": true, ` : "";
        for (const { kind, entry } of entries) {
          const group = `${surface}.matrix ${entry.label}`;
          let name: string, ts: string, rust: string;
          if (kind === "style") {
            const [s0, r0] = [styleBase("ts"), styleBase("rust")];
            const [s1, r1] = [withKey(s0, entry.key, entry.value), withKey(r0, entry.key, entry.value)];
            name = `${surface} matrix ${entry.label}: style ${printValue(s0)} -> ${printValue(s1)} -> ${printValue(s0)}`;
            ts = `{ ${tsOpening}"style": ${tsPhases([s0, s1])} }`;
            rust = viewWith(new Map([...opening, ["style", `style={${rustPhases("style", "style", [r0, r1], tagPath)}}`]]));
          } else {
            const a: Val = baseClass ? parseValue(attributeValue(baseClass.ts)) : { k: "str", text: `""` }, b: Val = { k: "str", text: JSON.stringify(entry.value) };
            name = `${surface} matrix ${entry.label}: ${classProp} ${printValue(a)} -> ${printValue(b)} -> ${printValue(a)}`;
            ts = `{ ${tsOpening}${JSON.stringify(classProp)}: ${tsPhases([a, b])} }`;
            rust = viewWith(new Map([...opening, [classProp!, `${classProp}={${rustPhases(classProp!, "scalar", [a, b], tagPath)}}`]]));
          }
          matrixReactive.cases.push({ name, group, needs: [group], steps: [0, 1, 0], kind: "pair", absent: false, ts, rust });
        }
      }
    }

    // The event check (TARVE_PARITY_EVENTS, src/events and generated/events): the base driven with
    // events (lib/events.ts) in two passes. Controlled: each value prop a handler sets (`onXChange`
    // sets `x`, `onChange` `value` or `checked`) bound to a signal that handler writes. Uncontrolled:
    // nothing writes back, and such a prop is left out (an intrinsic's `defaultValue` or
    // `defaultChecked` holds its first value instead) unless it is required. Both give the target
    // the other handlers the plan fires (`PLAN_HANDLERS`) as handlers doing nothing, so its nodes
    // hold them. The target's own `id` is left out where optional (but `EVENTS_KEEP_ID`): a Rust
    // node of an app's id keeps it when it is built again, so a node lost there would not show.
    const bound = new Map<string, { handlers: string[]; payload: string }>();
    for (const [handler, propInfo] of Object.entries(info.props) as [string, PropInfo][]) {
      if (propInfo.kind !== "event") continue;
      const changed = /^on([A-Z]\w*)Change$/.exec(handler)?.[1];
      const named = changed && changed[0]!.toLowerCase() + changed.slice(1);
      const prop = handler === "onChange" ? ["value", "checked"].find(p => info.props[p]?.kind === "value") : named && info.props[named]?.kind === "value" ? named : undefined;
      if (!prop || [prop, handler].some(p => skip[p] !== undefined || fixture.uncovered?.[p] !== undefined)) continue;
      const entry = bound.get(prop) ?? { handlers: [], payload: propInfo.signature?.params[0]?.type ?? "" };
      entry.handlers.push(handler);
      bound.set(prop, entry);
    }
    /**
     * A signal's first value for a payload, in both languages: the base's literal, else the sweep's
     * sample, else the type's empty one (`""`, `0`, `false`; for an optional one `undefined`, `None`).
     * A number's Rust type is the component's own. A payload of another type (`string | string[]`,
     * `DataGridSort | undefined`) takes the Rust type its handler declares, made from a string
     * literal (`ToggleGroupValue::from("a")`), else none while it may be undefined.
     */
    const first = (prop: string, payload: string, handler: string) => {
      const optional = payload.endsWith(" | undefined");
      const kind = ({ string: "str", number: "num", boolean: "bool" } as Record<string, "str" | "num" | "bool">)[optional ? payload.slice(0, -" | undefined".length) : payload];
      const given = baseAttrs.find((a: { name: string }) => a.name === prop);
      const sample = fixture.sweep?.samples?.[prop];
      const written = given ? { ts: attributeValue(given.ts), rust: attributeValue(given.rust) }
        : typeof sample === "string" ? { ts: JSON.stringify(sample), rust: rustString(sample) }
        : typeof sample === "number" || typeof sample === "boolean" ? { ts: String(sample), rust: String(sample) } : undefined;
      const [ts, rust] = written ? [parseValue(written.ts), parseValue(written.rust)] : [];
      const literalOf = (k: string) => ts?.k === k && rust?.k === k ? { ts: ts.text, rust: rust.text } : undefined;
      const declared = rustPayload(surface, handler)?.replace(/^Option<(.*)>$/, "$1");
      if (!kind) {
        if (!declared || !/^[A-Z]\w*$/.test(declared)) return undefined;
        const text = /(^|\| )string( \||$)/.test(payload) ? literalOf("str") : undefined;
        if (text) return { ts: text.ts, tsType: "", rust: optional ? `Some(${declared}::from(${text.rust}))` : `${declared}::from(${text.rust})`, plain: "" };
        return optional ? { ts: "undefined", tsType: "", rust: `None::<${declared}>`, plain: "" } : undefined;
      }
      const literal = literalOf(kind);
      let rustType = kind === "str" ? "String" : "bool";
      if (kind === "num") {
        if (!declared) throw new Error(`${rel(file)}: the event check finds no Rust payload type of ${surface}'s ${handler} (\`${snake(handler)}: Option<Callback<…>>\`)`);
        rustType = declared;
      }
      if (!literal && optional) {
        if (!/^(String|bool|[fiu](8|16|32|64|size))$/.test(rustType)) throw new Error(`${rel(file)}: ${surface}'s ${handler} gives ${rustType}, no type \`None::<…>\` can name here`);
        return { ts: "undefined", tsType: `<${payload}>`, rust: `None::<${rustType}>`, plain: "" };
      }
      const plain = literal?.rust ?? { str: `""`, num: "0", bool: "false" }[kind];
      let value = kind === "str" ? `String::from(${plain})` : plain;
      if (rustType === "f64" && !/[.eE]/.test(value)) value += ".0";
      return { ts: literal?.ts ?? { str: `""`, num: "0", bool: "false" }[kind], tsType: `<${payload}>`, rust: optional ? `Some(${value})` : value, plain };
    };
    type Attr = { name: string; ts: string; rust: string };
    const handlersBound = new Set([...bound.values()].flatMap(b => b.handlers));
    const keepsId = info.props.id?.required || surface in EVENTS_KEEP_ID;
    const common: Attr[] = baseAttrs.filter((a: Attr) => !(a.name === "id" && !keepsId) && !bound.has(a.name) && !handlersBound.has(a.name));
    const controlled = [...common], uncontrolled = [...common], tsSetup: string[] = [], rustSetup: string[] = [];
    for (const [prop, { handlers, payload }] of bound) {
      const given = baseAttrs.find((a: Attr) => a.name === prop);
      // What the base keeps closed (`open={false}`) starts open, as in the matrix: closing it shows.
      const value = prop === "open" && given && attributeValue(given.ts) === "false" ? { ts: "true", tsType: "", rust: "true", plain: "true" } : first(prop, payload, handlers[0]!);
      if (!value) {
        eventsUnbound[`${surface}.${prop}`] = `${handlers.join(", ")} gives ${payload}: no first value for it (neither a primitive nor a Rust type made from a string the base or the sweep gives)`;
        if (given) controlled.push(given), uncontrolled.push(given);
        continue;
      }
      const s = `__e${tsSetup.length}`;
      tsSetup.push(`const ${s} = signal${value.tsType}(${value.ts});`);
      rustSetup.push(`let ${s} = signal(${value.rust});`);
      controlled.push({ name: prop, ts: `${prop}={${s}.value}`, rust: `${prop}={move || ${s}.get()}` });
      for (const handler of handlers) controlled.push({ name: handler, ts: `${handler}={next => { ${s}.value = next; }}`, rust: `${handler}={move |next| { ${s}.set(next); }}` });
      const holder = `default${prop[0]!.toUpperCase()}${prop.slice(1)}`;
      if (info.props[holder] && value.plain) uncontrolled.push({ name: holder, ts: `${holder}={${value.ts}}`, rust: `${holder}={${value.plain}}` });
      else if (info.props[prop]!.required && given) uncontrolled.push(given);
    }
    // The handlers the plan fires, each the target takes and the pass does not give: the sweep's
    // handler, which does nothing (in the uncontrolled pass a bound one too: nothing writes back).
    for (const attrs of [controlled, uncontrolled]) {
      for (const handler of PLAN_HANDLERS) {
        const propInfo = info.props[handler] as PropInfo | undefined;
        if (propInfo?.kind !== "event" || skip[handler] !== undefined || fixture.uncovered?.[handler] !== undefined || attrs.some(a => a.name === handler)) continue;
        const sample = samplesFor(handler, propInfo, fixture.sweep?.samples?.[handler], sharedHandlers.get(handler))[0];
        if (sample) attrs.push({ name: handler, ts: sample.ts, rust: sample.rust });
      }
    }
    const passes: [string, Attr[], string[], string[]][] = [["uncontrolled", uncontrolled, [], []], ...tsSetup.length ? [["controlled", controlled, tsSetup, rustSetup] as [string, Attr[], string[], string[]]] : []];
    for (const [pass, attrs, ts, rust] of passes) {
      const name = `${surface}/events:${pass}`;
      const written = markupWith(attrs);
      const wrapped = windowed(name, markup, source, written.ts, written.rust);
      events.push({ name, fn: `events_${pass}`, ts: { setup: ts.join("\n    "), markup: wrapped.ts }, rust: { setup: rust, markup: wrapped.rust }, steps: [], events: true });
    }
    eventsCounts.uncontrolled++;
    if (tsSetup.length) { eventsCounts.controlled++; eventsCounts.bound += tsSetup.length; }
  }
  scenarioCount += scenarios.length;
  imports.forEach(name => coreImports.add(name));
  const names = new Set<string>();
  for (const scenario of scenarios) {
    if (names.has(scenario.name)) throw new Error(`${rel(file)}: two scenarios named ${scenario.name}`);
    names.add(scenario.name);
  }

  // The TSX module.
  const tsFile = join(TS_OUT, relative(FIXTURES, file));
  /** The TSX imports of a module at `at`: @tarve/core's, and the helpers the source names. */
  const importsAt = (at: string) => {
    const lines = [`import { ${[...imports].sort().join(", ")} } from "@tarve/core";`];
    if (usesHelpers) {
      lines.push(`import * as helpers from "${relative(dirname(at), HELPERS).replaceAll("\\", "/").replace(/\.tsx$/, "")}";`);
      const names = source.statements.filter((s: any) => is(s, "ImportDeclaration") && /helpers$/.test(s.moduleSpecifier.text)).flatMap((s: any) => s.importClause.namedBindings.elements.map((e: any) => e.getText(source)));
      lines.push(`const { ${names.join(", ")} } = helpers;`);
    }
    return lines;
  };
  const header = `// Generated by rust/parity/generate.ts from ${rel(file)}: do not edit.\n`;
  const tsModule = (at: string, list: Emitted[]) => {
    const parts = list.map((s, i) => s.parts ? `const parts${i} = [\n${s.parts.ts.map(part => `  () => (\n${part}\n  ),`).join("\n")}\n];\nconst window${i} = (children: unknown[]) => (\n${s.parts.window}\n);\n` : "").join("");
    const tsBody = list.map((s, i) => {
      const setup = s.ts.setup ? `\n    ${s.ts.setup}` : "";
      const markup = s.parts ? `window${i}(parts${i}.map(part => part()))` : s.ts.markup;
      return `  {\n    name: ${JSON.stringify(s.name)}, source: ${JSON.stringify(rel(file))}, steps: ${JSON.stringify(s.steps)},${s.viewport ? ` viewport: ${JSON.stringify(s.viewport)},` : ""}${s.instances ? ` instances: ${JSON.stringify(s.instances)},` : ""}${s.parts ? ` parts: parts${i}, window: window${i},` : ""}${s.events ? " events: true," : ""}\n    make: () => {${setup}\n    return () => (\n${markup}\n    );\n    },\n  },`;
    }).join("\n");
    outputs.set(at, `${header}/* eslint-disable */\n${importsAt(at).join("\n")}\nimport type { GeneratedScenario } from "${relative(dirname(at), join(PARITY, "lib", "scenario")).replaceAll("\\", "/")}";\n\n${parts}${parts ? "\n" : ""}export const scenarios: GeneratedScenario[] = [\n${tsBody}\n];\n`);
  };
  tsModule(tsFile, scenarios);

  // The Rust module.
  const rsBody = scenarios.map(s => {
    const setup = s.rust.setup.map(line => `    ${line}\n`).join("");
    return `/// ${s.name}\npub fn ${s.fn}() -> impl View {\n${setup}    view! {\n${s.rust.markup}\n    }\n}\n`;
  }).join("\n");
  const table = (list: Emitted[]) => list.map(s => `    Scenario { name: ${rustString(s.name)}, mount: |viewport| mount(${s.fn}, viewport) },`).join("\n");
  const declarations = [...records.values()].map(record => record.declaration + "\n").join("");
  outputs.set(join(RS_OUT, `${prefix}.rs`), `${header}#![allow(non_snake_case, unused)]\nuse crate::prelude::*;\n\n${declarations}${rsBody}\npub static SCENARIOS: &[Scenario] = &[\n${table(scenarios)}\n];\n`);

  // The reactive check's modules.
  const reactiveModule = (module: ReactiveModule, tsReactive: string, rsFile: string) => {
    const names = new Set<string>();
    for (const c of module.cases) {
      if (names.has(c.name)) throw new Error(`${rel(file)}: two reactive cases named ${c.name}`);
      names.add(c.name);
    }
    const tsCases = module.cases.map(c => `  { fixture: ${JSON.stringify(surface)}, name: ${JSON.stringify(c.name)}, absent: ${c.absent}, steps: ${JSON.stringify(c.steps)}, view: p => ${c.call ?? "inst"}(${c.ts}) },`).join("\n");
    const tsKids = module.kids ? `\nconst kids = (children: unknown) => (\n${module.kids.ts}\n);\n` : "";
    outputs.set(tsReactive, `${header}/* eslint-disable */\n${importsAt(tsReactive).join("\n")}\nimport type { ReactiveCase } from "${relative(dirname(tsReactive), join(PARITY, "lib", "scenario")).replaceAll("\\", "/")}";\n\nconst inst = (extra: Record<string, unknown>) => (\n${module.ts}\n);\n${tsKids}\nexport const cases: ReactiveCase[] = [\n${tsCases}\n];\n`);
    // One function per prop (or pair): a prop whose setter takes no reactive value fails to
    // compile, so naming it in TARVE_PARITY_REACTIVE_SKIP leaves out every function that binds it
    // and the others still run. Its cases by index.
    const groups = [...new Set(module.cases.map(c => c.group))];
    const view = (markup: string) => /^(inst|kids)!/.test(markup) ? markup : `view! {\n${markup}\n            }`;
    const fns = groups.map((group, p) => {
      const arms: string[] = [];
      let needs: string[] = [];
      module.cases.forEach((c, index) => {
        if (c.group !== group) return;
        needs = c.needs;
        const gate = c.absent ? `            #[cfg(feature = "absent")]\n` : "";
        arms.push(`${gate}            ${index} => ${view(c.rust)}.into_node(),`);
        if (c.fresh !== undefined) arms.push(`${gate}            ${module.cases.length + index} => ${view(c.fresh)}.into_node(),`);
      });
      const skip = `any(${needs.map(need => `tarve_reactive_skip = ${JSON.stringify(need)}`).join(", ")})`;
      return `/// ${group}\n#[cfg(not(${skip}))]\nfn p${p}(case: usize, __phase: Signal<usize>) -> Option<Node> {\n    Some(match case {\n${arms.join("\n")}\n        _ => return None,\n    })\n}\n#[cfg(${skip})]\nfn p${p}(_: usize, _: Signal<usize>) -> Option<Node> {\n    None\n}\n`;
    });
    const entries = module.cases.map((c, index) => `    Case { view: p${groups.indexOf(c.group)}, index: ${index}, fresh: ${c.fresh === undefined ? "None" : `Some(${module.cases.length + index})`}, absent: ${c.absent}, steps: &[${c.steps.join(", ")}], name: ${rustString(c.name)} },`);
    const reactiveDeclarations = [...module.records.values()].map(record => record.declaration + "\n").join("");
    const kidsMacro = module.kids ? `/// The base with its target's children \`$c\`.\nmacro_rules! kids {\n    ($($c:tt)*) => {\n        view! {\n${module.kids.rust}\n        }\n    };\n}\n\n` : "";
    outputs.set(rsFile, `${header}#![allow(non_snake_case, unused)]\nuse crate::prelude::*;\n\n${reactiveDeclarations}/// The base with \`$extra\` attributes added.\nmacro_rules! inst {\n    ($($extra:tt)*) => {\n        view! {\n${module.rust}\n        }\n    };\n}\n\n${kidsMacro}/// The base as written: the fresh render an absent case of a prop it does not set must equal.\npub fn base() -> Node {\n    inst!().into_node()\n}\n\n${fns.join("\n")}\npub static CASES: &[Case] = &[\n${entries.join("\n")}\n];\n`);
  };
  if (reactive?.cases.length) {
    const tsReactive = join(TS_OUT, "reactive", relative(FIXTURES, file));
    reactiveModule(reactive, tsReactive, join(RS_REACTIVE, `${prefix}.rs`));
    reactiveRegistry.push({ fixture: surface, module: prefix, tsFile: tsReactive });
    for (const c of reactive.cases) reactiveCounts[c.kind]++;
  }

  // The matrix's modules: each instance a function of its own, which the build leaves out (a
  // placeholder in its place) when TARVE_PARITY_MATRIX_SKIP names it, as `Surface label`: an
  // instance that does not compile leaves the others to run.
  if (matrix) {
    const tsMatrix = join(TS_MATRIX, relative(FIXTURES, file));
    tsModule(tsMatrix, matrix.scenarios);
    const fns = matrix.fns.map((f, index) => {
      // Left out when TARVE_PARITY_MATRIX_SKIP names it, or TARVE_PARITY_MATRIX_ONLY names other labels.
      const gate = `any(tarve_matrix_skip = ${JSON.stringify(`${surface} ${f.label}`)}, all(tarve_matrix_only_set, not(tarve_matrix_only = ${JSON.stringify(f.label)})))`;
      const [returns, end] = f.view ? ["impl View", ""] : ["Node", ".into_node()"];
      return `/// ${surface} ${f.label}\n#[cfg(not(${gate}))]\nfn m${index}() -> ${returns} {\n    view! {\n${f.rust}\n    }${end}\n}\n#[cfg(${gate})]\nfn m${index}() -> ${returns} {\n    view! {\n${f.leftOut}\n    }${end}\n}\n`;
    }).join("\n");
    const sweeps = matrix.scenarios.filter(s => s.rust.markup).map(s => `/// ${s.name}\npub fn ${s.fn}() -> impl View {\n    view! {\n${s.rust.markup}\n    }\n}\n`).join("\n");
    outputs.set(join(RS_MATRIX, `${prefix}.rs`), `${header}#![allow(non_snake_case, unused)]\nuse crate::prelude::*;\n\n${declarations}${fns}\n${sweeps}\npub static SCENARIOS: &[Scenario] = &[\n${table(matrix.scenarios)}\n];\n`);
    matrixRegistry.push({ fixture: surface, module: prefix, tsFile: tsMatrix });
  }
  if (matrixReactive?.cases.length) {
    const tsReactive = join(TS_MATRIX, "reactive", relative(FIXTURES, file));
    reactiveModule(matrixReactive, tsReactive, join(RS_MATRIX_REACTIVE, `${prefix}.rs`));
    matrixReactiveRegistry.push({ fixture: surface, module: prefix, tsFile: tsReactive });
    matrixCounts.reactive += matrixReactive.cases.length;
  }
  // The event check's modules: each scenario left out of the build when TARVE_PARITY_EVENTS_SKIP
  // names it (one that does not compile leaves the others to run).
  if (events.length) {
    const tsEvents = join(TS_EVENTS, relative(FIXTURES, file));
    tsModule(tsEvents, events);
    outputs.set(join(RS_EVENTS, `${prefix}.rs`), `${header}#![allow(non_snake_case, unused)]\nuse crate::prelude::*;\n\n${declarations}${eventsModule(events)}`);
    eventsRegistry.push({ fixture: surface, module: prefix, tsFile: tsEvents });
  }
  registry.push({ fixture: surface, module: prefix, scenarios: scenarios.map(s => s.name), source: rel(file), tsFile });
}
// The fixtures are TSX the checker accepts: what they render is what an app could write.
const typeErrors: string[] = [];
for (const file of [...sources, HELPERS]) {
  for (const diagnostic of project.program.getSemanticDiagnostics(file.replaceAll("\\", "/"))) {
    const at = sourceFile(file).getLineAndCharacterOfPosition(diagnostic.pos);
    typeErrors.push(`${rel(file)}:${at.line + 1}:${at.character + 1}: TS${diagnostic.code} ${diagnostic.text}`);
  }
}
close();

for (const name of Object.keys(inventory.elements)) if (!seenSurfaces.has(name)) missingSurfaces.push(`<${name}>`);
for (const name of Object.keys(inventory.components)) if (!seenSurfaces.has(name)) missingSurfaces.push(name);

// The reactive check's structural cases (no fixture: compiled and run whatever TARVE_PARITY_FIXTURES
// chooses): a keyed list reordered, its items keeping explicit ids, a closure child swapped
// between two views under one id, and what the fixtures' children cases do not reach in lists and
// tables: numbering from `start`, a row background, spans into and across an added row, the header
// text of cells a `<thead>` row gains.
const structural = [
  {
    name: "structural: keyed list [1, 2, 3] -> [3, 1, 2], an id per item",
    ts: `<Column>{(p.value === 0 ? [1, 2, 3] : [3, 1, 2]).map(i => <Text key={i} id={\`item-\${i}\`}>{\`item \${i}\`}</Text>)}</Column>`,
    setup: `let items = move || (if __phase.get() == 0 { [1, 2, 3] } else { [3, 1, 2] }).into_iter().map(|i| view! { <Text key={i} id={format!("item-{}", i)}>{format!("item {}", i)}</Text> });`,
    rust: `<Column>{items}</Column>`,
  },
  {
    name: `structural: closure child <Text id="same"> -> <Row id="same">`,
    ts: `<Column>{p.value === 0 ? <Text id="same">one</Text> : <Row id="same"><Text>two</Text></Row>}</Column>`,
    setup: `let child = move || if __phase.get() == 0 { view! { <Text id="same">"one"</Text> } } else { view! { <Row id="same"><Text>"two"</Text></Row> } };`,
    rust: `<Column>{child}</Column>`,
  },
  {
    name: "structural: <ol start={5}> items from a keyed list [1, 2, 3] -> [3, 4, 1]",
    ts: `<ol start={5}>{(p.value === 0 ? [1, 2, 3] : [3, 4, 1]).map(i => <li key={i}>{\`item \${i}\`}</li>)}</ol>`,
    setup: `let rows = move || if __phase.get() == 0 { vec![1, 2, 3] } else { vec![3, 4, 1] };`,
    rust: `<ol start={5}><For each={move || rows()} key={|row: &i32| *row}>{|row: i32| view! { <li>{format!("item {}", row)}</li> }}</For></ol>`,
  },
  {
    name: "structural: table rows from a keyed list in a <tbody> [1, 2] -> [2, 3, 1]",
    ts: `<table><thead><tr><th>h</th></tr></thead><tbody>{(p.value === 0 ? [1, 2] : [2, 3, 1]).map(i => <tr key={i} style={{ background: "#eeeeee" }}><td>{\`row \${i}\`}</td></tr>)}</tbody></table>`,
    setup: `let rows = move || if __phase.get() == 0 { vec![1, 2] } else { vec![2, 3, 1] };`,
    rust: `<table><thead><tr><th>"h"</th></tr></thead><tbody><For each={move || rows()} key={|row: &i32| *row}>{|row: i32| view! { <tr style={{ background: "#eeeeee" }}><td>{format!("row {}", row)}</td></tr> }}</For></tbody></table>`,
  },
  {
    name: "structural: table row spanning 3 columns hidden -> shown",
    ts: `<table><tr><td rowSpan={2}>a</td></tr>{p.value === 0 ? null : <tr inert><td colSpan={3}>wide</td></tr>}</table>`,
    setup: `let wide = move || __phase.get() == 1;`,
    rust: `<table><tr><td rowSpan={2}>"a"</td></tr><Show when={move || wide()}><tr inert><td colSpan={3}>"wide"</td></tr></Show></table>`,
  },
  // An app's component with props (helpers' Labeled) keyed: reordered with one relabelled, one
  // removed, in conditionals under keys that change, and in keyed Fragments.
  {
    name: "structural: keyed components with props [1, 2, 3] -> [3, 1, 2], 2 relabelled",
    ts: `<Column>{(p.value === 0 ? [1, 2, 3] : [3, 1, 2]).map(i => <Labeled key={i} label={"item " + i + (i === 2 && p.value === 1 ? "!" : "")} />)}</Column>`,
    setup: `let items = move || (if __phase.get() == 0 { [1, 2, 3] } else { [3, 1, 2] }).into_iter().map(|i| view! { <Labeled key={i} label={format!("item {}{}", i, if i == 2 && __phase.get() == 1 { "!" } else { "" })} /> }).collect::<Vec<_>>();`,
    rust: `<Column>{items}</Column>`,
  },
  {
    name: "structural: keyed components with props [1, 2, 3] -> [1, 3]",
    ts: `<Column>{(p.value === 0 ? [1, 2, 3] : [1, 3]).map(i => <Labeled key={i} label={"item " + i} />)}</Column>`,
    setup: `let items = move || (if __phase.get() == 0 { vec![1, 2, 3] } else { vec![1, 3] }).into_iter().map(|i| view! { <Labeled key={i} label={format!("item {}", i)} /> }).collect::<Vec<_>>();`,
    rust: `<Column>{items}</Column>`,
  },
  {
    name: "structural: keyed components with props in conditionals, keys changed",
    ts: `<Column>{p.value === 0 ? <Labeled key="a" label="one" /> : <Labeled key="b" label="two" />}{p.value === 0 && <Labeled key="c" label="three" />}</Column>`,
    setup: `let first = move || if __phase.get() == 0 { view! { <Labeled key="a" label="one" /> } } else { view! { <Labeled key="b" label="two" /> } }; let second = move || (__phase.get() == 0).then(|| view! { <Labeled key="c" label="three" /> });`,
    rust: `<Column>{first}{second}</Column>`,
  },
  {
    name: "structural: keyed Fragments of components with props [1, 2] -> [2, 1]",
    ts: `<Column>{(p.value === 0 ? [1, 2] : [2, 1]).map(i => <Fragment key={i}><Labeled label={"item " + i} /><Text>{"after " + i}</Text></Fragment>)}</Column>`,
    setup: `let rows = move || if __phase.get() == 0 { vec![1, 2] } else { vec![2, 1] };`,
    rust: `<Column><For each={rows} key={|row: &i32| *row}>{|i: i32| view! { <Fragment key={i}><Labeled label={format!("item {}", i)} /><Text>{format!("after {}", i)}</Text></Fragment> }}</For></Column>`,
  },
  {
    name: "structural: <thead> row cells from a closure 1 -> 3",
    ts: `<table><thead><tr>{(p.value === 0 ? [0] : [0, 1, 2]).map(i => <td key={i}>{String(i)}</td>)}</tr></thead></table>`,
    setup: `let cells = move || { let count = if __phase.get() == 0 { 1 } else { 3 }; (0..count).map(|i| view! { <td>{i.to_string()}</td> }).collect::<Vec<_>>() };`,
    rust: `<table><thead><tr>{cells}</tr></thead></table>`,
  },
];
{
  const header = "// Generated by rust/parity/generate.ts: do not edit.\n";
  const window = (body: string) => `<Window title="structural reactive" width={800} height={600}>\n${body}\n</Window>`;
  const tsFile = join(TS_OUT, "reactive", "structural.tsx");
  outputs.set(tsFile, `${header}/* eslint-disable */\nimport { Column, Row, Text, Window } from "@tarve/core";\nimport { Fragment } from "@tarve/core/jsx-runtime";\nimport { Labeled } from "../../fixtures/helpers";\nimport type { ReactiveCase } from "../../lib/scenario";\n\nexport const cases: ReactiveCase[] = [\n${structural.map(c => `  { fixture: "", name: ${JSON.stringify(c.name)}, absent: false, steps: [0, 1, 0], view: p => (\n${window(c.ts)}\n  ) },`).join("\n")}\n];\n`);
  const arms = structural.map((c, index) => `            ${index} => {\n                ${c.setup}\n                view! {\n${window(c.rust)}\n                }.into_node()\n            }`);
  const entries = structural.map((c, index) => `    Case { view: cases, index: ${index}, fresh: None, absent: false, steps: &[0, 1, 0], name: ${rustString(c.name)} },`);
  outputs.set(join(RS_REACTIVE, "structural.rs"), `${header}#![allow(non_snake_case, unused)]\nuse crate::prelude::*;\n\n/// No base: no case here leaves a prop out.\npub fn base() -> Node {\n    ().into_node()\n}\n\nfn cases(case: usize, __phase: Signal<usize>) -> Option<Node> {\n    Some(match case {\n${arms.join("\n")}\n        _ => return None,\n    })\n}\n\npub static CASES: &[Case] = &[\n${entries.join("\n")}\n];\n`);
  reactiveRegistry.push({ module: "structural", tsFile });
}

// The event check's rows scenarios (lib/rows.ts), under the fixture name `rows`.
{
  const header = "// Generated by rust/parity/generate.ts from rust/parity/lib/rows.ts: do not edit.\n";
  const window = (name: string, body: string, rust: boolean) => `<Window title=${rust ? rustString(name) : `{${JSON.stringify(name)}}`} width={800} height={600}>\n${body}\n</Window>`;
  const tsFile = join(TS_EVENTS, "rows.tsx");
  const tsCases = ROWS.map(c => `  {\n    name: ${JSON.stringify(c.name)}, source: "rust/parity/lib/rows.ts", steps: [], events: true, script: ${JSON.stringify(c.script)},\n    make: () => {\n    ${c.ts.setup}\n    return () => (\n${window(c.name, c.ts.markup, false)}\n    );\n    },\n  },`);
  outputs.set(tsFile, `${header}/* eslint-disable */\nimport { ${ROWS_IMPORTS.join(", ")} } from "@tarve/core";\nimport { Counter, TodoItem } from "../../fixtures/helpers";\nimport type { GeneratedScenario } from "../../lib/scenario";\n\nexport const scenarios: GeneratedScenario[] = [\n${tsCases.join("\n")}\n];\n`);
  const list: Emitted[] = ROWS.map((c, index) => ({ name: c.name, fn: `r${index}`, ts: { setup: "", markup: "" }, rust: { setup: c.rust.setup, markup: window(c.name, c.rust.markup, true) }, steps: [], events: true }));
  outputs.set(join(RS_EVENTS, "rows.rs"), `${header}#![allow(non_snake_case, unused)]\nuse crate::prelude::*;\n\n${ROWS_RECORD}\n${eventsModule(list)}`);
  eventsRegistry.push({ fixture: "rows", module: "rows", tsFile });
}

// The registries.
registry.sort((a, b) => a.module.localeCompare(b.module));
outputs.set(join(TS_OUT, "index.ts"), `// Generated by rust/parity/generate.ts: do not edit.\nimport type { GeneratedScenario } from "../lib/scenario";\n${registry.map((r, i) => `import { scenarios as m${i} } from "./${relative(TS_OUT, r.tsFile).replaceAll("\\", "/").replace(/\.tsx$/, "")}";`).join("\n")}\n\nexport const scenarios: GeneratedScenario[] = [${registry.map((_, i) => `...m${i}`).join(", ")}];\n`);
// Each module under its fixture's name: build.rs finds the modules TARVE_PARITY_FIXTURES names by them.
const listed = (r: { fixture?: string; module: string }) => `${r.fixture ? `/// ${r.fixture}\n` : ""}#[rustfmt::skip]\npub mod ${r.module};`;
outputs.set(join(RS_OUT, "mod.rs"), `// Generated by rust/parity/generate.ts: do not edit (rustfmt would make them stale). Each module\n// under its fixture's name, which build.rs reads.\n${registry.map(listed).join("\n")}\n\n/// Every scenario, in the order rust/parity/generated/index.ts lists them.\npub static ALL: &[&[crate::Scenario]] = &[\n${registry.map(r => `    ${r.module}::SCENARIOS,`).join("\n")}\n];\n`);
reactiveRegistry.sort((a, b) => a.module.localeCompare(b.module));
outputs.set(join(TS_OUT, "reactive", "index.ts"), `// Generated by rust/parity/generate.ts: do not edit.\nimport type { ReactiveCase } from "../../lib/scenario";\n${reactiveRegistry.map((r, i) => `import { cases as m${i} } from "./${relative(join(TS_OUT, "reactive"), r.tsFile).replaceAll("\\", "/").replace(/\.tsx$/, "")}";`).join("\n")}\n\nexport const cases: ReactiveCase[] = [${reactiveRegistry.map((_, i) => `...m${i}`).join(", ")}];\n`);
outputs.set(join(RS_REACTIVE, "mod.rs"), `// Generated by rust/parity/generate.ts: do not edit. build.rs compiles the modules TARVE_PARITY_FIXTURES names\n// (by the fixture name above each; one with none always) into tests/reactive.rs, which runs them\n// (rust/parity/tokencheck tokenizes them all).\n${reactiveRegistry.map(listed).join("\n")}\n`);
// The matrix's: build.rs compiles them instead of the fixtures' under TARVE_PARITY_MATRIX.
for (const list of [matrixRegistry, matrixReactiveRegistry]) list.sort((a, b) => a.module.localeCompare(b.module));
const tsIndex = (dir: string, list: { tsFile: string }[], type: string, name: string) => `// Generated by rust/parity/generate.ts: do not edit.\nimport type { ${type} } from "${relative(dir, join(PARITY, "lib", "scenario")).replaceAll("\\", "/")}";\n${list.map((r, i) => `import { ${name} as m${i} } from "./${relative(dir, r.tsFile).replaceAll("\\", "/").replace(/\.tsx$/, "")}";`).join("\n")}\n\nexport const ${name}: ${type}[] = [${list.map((_, i) => `...m${i}`).join(", ")}];\n`;
outputs.set(join(TS_MATRIX, "index.ts"), tsIndex(TS_MATRIX, matrixRegistry, "GeneratedScenario", "scenarios"));
outputs.set(join(TS_MATRIX, "reactive", "index.ts"), tsIndex(join(TS_MATRIX, "reactive"), matrixReactiveRegistry, "ReactiveCase", "cases"));
outputs.set(join(RS_MATRIX, "mod.rs"), `// Generated by rust/parity/generate.ts: do not edit. build.rs compiles the modules TARVE_PARITY_FIXTURES names\n// (by the fixture name above each) instead of src/fixtures' when TARVE_PARITY_MATRIX is set.\n${matrixRegistry.map(listed).join("\n")}\n`);
outputs.set(join(RS_MATRIX_REACTIVE, "mod.rs"), `// Generated by rust/parity/generate.ts: do not edit. build.rs compiles the modules TARVE_PARITY_FIXTURES names\n// (by the fixture name above each) instead of src/reactive's when TARVE_PARITY_MATRIX is set.\n${matrixReactiveRegistry.map(listed).join("\n")}\n`);
// The event check's: build.rs compiles them instead of the fixtures' under TARVE_PARITY_EVENTS.
eventsRegistry.sort((a, b) => a.module.localeCompare(b.module));
outputs.set(join(TS_EVENTS, "index.ts"), tsIndex(TS_EVENTS, eventsRegistry, "GeneratedScenario", "scenarios"));
outputs.set(join(RS_EVENTS, "mod.rs"), `// Generated by rust/parity/generate.ts: do not edit. build.rs compiles the modules TARVE_PARITY_FIXTURES names\n// (by the fixture name above each) instead of src/fixtures' when TARVE_PARITY_EVENTS is set.\n${eventsRegistry.map(listed).join("\n")}\n`);
// Coverage.
const gaps: string[] = [];
const report: Record<string, { props: number; covered: number; uncovered: Record<string, string> }> = {};
let totalProps = 0, coveredProps = 0, explained = 0;
for (const [group, record] of [["elements", inventory.elements], ["components", inventory.components]] as const) {
  for (const [name, surface] of Object.entries(record)) {
    const key = group === "elements" ? `<${name}>` : name;
    const props = covered.get(name);
    const reasons = uncoveredReasons.get(name) ?? {};
    const entry = report[key] = { props: 0, covered: 0, uncovered: {} as Record<string, string> };
    for (const prop of Object.keys(surface.props)) {
      entry.props++; totalProps++;
      if (props?.has(prop)) { entry.covered++; coveredProps++; continue; }
      if (reasons[prop]) { entry.uncovered[prop] = reasons[prop]!; explained++; continue; }
      if (seenSurfaces.has(name)) gaps.push(`${key}.${prop} (${surface.props[prop]!.type})`);
    }
  }
}
const summary = {
  surfaces: { elements: Object.keys(inventory.elements).length, components: Object.keys(inventory.components).length, withFixture: seenSurfaces.size, missing: missingSurfaces },
  props: { total: totalProps, covered: coveredProps, explained, gaps: gaps.length },
  fixtures: sources.length, scenarios: scenarioCount, sweepInstances,
  reactive: { cases: reactiveCounts.prop, absentCases: reactiveCounts.absent, stylePairs: reactiveCounts.pair, children: reactiveCounts.children, structural: structural.length, unchecked: Object.keys(reactiveUnchecked).length },
  matrix: { surfaces: matrixRegistry.length, styleInstances: matrixCounts.style, classInstances: matrixCounts.class, classFamilies: CLASSES.entries.length, rustOnlyClassFamilies: CLASSES.rustOnly, reactiveCases: matrixCounts.reactive },
  events: { uncontrolled: eventsCounts.uncontrolled, controlled: eventsCounts.controlled, boundProps: eventsCounts.bound, rows: ROWS.length, unbound: Object.keys(eventsUnbound).length },
};
outputs.set(join(PARITY, "coverage.json"), stableJson({ summary, surfaces: report, gaps, reactiveUnchecked, matrixUntyped, eventsUnbound }, 3));

let stale = 0;
const generatedDirs = [TS_OUT, RS_OUT, RS_REACTIVE, RS_MATRIX, RS_MATRIX_REACTIVE, RS_EVENTS];
for (const [file, text] of outputs) {
  const current = existsSync(file) ? readFileSync(file, "utf8").replaceAll("\r\n", "\n") : undefined;
  if (current === text) continue;
  stale++;
  if (check) console.error("stale:", rel(file));
  else { ensureDir(file); writeFileSync(file, text); }
}
for (const dir of generatedDirs) {
  if (!existsSync(dir)) continue;
  for (const file of walk(dir)) {
    if (outputs.has(file)) continue;
    stale++;
    if (check) console.error("not generated by any fixture:", rel(file));
    else rmSync(file);
  }
}
console.log(JSON.stringify(summary.props), `fixtures ${summary.fixtures}, scenarios ${scenarioCount}, sweep instances ${sweepInstances}, surfaces ${seenSurfaces.size}/${summary.surfaces.elements + summary.surfaces.components}, reactive cases ${reactiveCounts.prop} (+${reactiveCounts.absent} absent, ${reactiveCounts.pair} style pairs, ${reactiveCounts.children} children, ${structural.length} structural; ${summary.reactive.unchecked} props unchecked), matrix ${matrixCounts.style} style + ${matrixCounts.class} class instances on ${matrixRegistry.length} surfaces, ${matrixCounts.reactive} reactive, events ${eventsCounts.uncontrolled} uncontrolled + ${eventsCounts.controlled} controlled (${eventsCounts.bound} props bound, ${summary.events.unbound} not) + ${ROWS.length} rows`);
if (missingSurfaces.length) console.error(`no fixture for ${missingSurfaces.length}: ${missingSurfaces.join(" ")}`);
if (gaps.length) console.error(`props neither covered nor explained (${gaps.length}):\n  ${gaps.slice(0, 200).join("\n  ")}${gaps.length > 200 ? "\n  …" : ""}`);
if (typeErrors.length) console.error(`fixture type errors (${typeErrors.length}):\n  ${typeErrors.slice(0, 100).join("\n  ")}${typeErrors.length > 100 ? "\n  …" : ""}`);
if (check && (stale || missingSurfaces.length || gaps.length || typeErrors.length)) process.exit(1);
if (!check) console.log(`wrote ${stale} changed files`);
