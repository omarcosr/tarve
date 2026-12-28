// The public surface of @tarve/core, read from its TypeScript sources with the compiler's checker:
// intrinsic elements (JSX.IntrinsicElements), the components and other values index.ts exports,
// every prop with its type, required flag and union values, the events and their payloads, the
// AppHandle methods and AppOptions. rust/parity/coverage.ts holds the Rust runtime to it.
//   bun rust/parity/inventory.ts           write rust/parity/inventory.json
//   bun rust/parity/inventory.ts --check   fail when inventory.json is stale
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { PARITY, openProject, repoPath } from "./lib/project";
import { stableJson } from "./lib/json";

type Literal = string | number | boolean;
export interface Param { name: string; type: string; optional?: true; rest?: true }
export interface Signature { params: Param[]; returns: string }
export interface PropInfo {
  type: string;
  required?: true;
  values?: Literal[];
  kind: "key" | "ref" | "children" | "style" | "event" | "callback" | "aria" | "value";
  from: string;
  signature?: Signature;
}
export interface Surface { source: string; propsType: string; props: Record<string, PropInfo> }
export interface Inventory {
  elements: Record<string, Surface>;
  components: Record<string, Surface>;
  events: Record<string, { signatures: string[]; usedBy: string[] }>;
  payloads: Record<string, Record<string, string>>;
  appHandle: Record<string, { kind: "method" | "property"; type: string; optional?: true; signatures?: Signature[] }>;
  appOptions: Record<string, PropInfo>;
  functions: Record<string, { source: string; signatures: Signature[] }>;
  classes: Record<string, { source: string; members: string[] }>;
  values: Record<string, { source: string; type: string }>;
  types: string[];
  counts: Record<string, number>;
}

const check = process.argv.includes("--check");
const OUT = join(PARITY, "inventory.json");

const { api, ast, checker, sourceFile, close } = await openProject();
const { SymbolFlags, SignatureKind, TypeFlags } = api;
const { SyntaxKind } = ast;
type Sym = ReturnType<typeof checker.getPropertiesOfType>[number];
type Type = NonNullable<ReturnType<typeof checker.getTypeOfSymbol>>;
type Sig = ReturnType<typeof checker.getSignaturesOfType>[number];

const typeText = new Map<number, string>();
function text(type: Type | undefined): string {
  if (!type) return "unknown";
  let out = typeText.get(type.id);
  if (out === undefined) typeText.set(type.id, out = checker.typeToString(type).replace(/\s+/g, " "));
  return out;
}
const nonNull = (type: Type) => checker.getNonNullableType(type) ?? type;

function literals(type: Type): Literal[] | undefined {
  const members = type.isUnionType() ? type.getTypes() ?? [] : [type];
  const values: Literal[] = [];
  for (const member of members) {
    if (member.isStringLiteralType() || member.isNumberLiteralType()) values.push(member.value as Literal);
    else if (member.flags & TypeFlags.BooleanLiteral) values.push(text(member) === "true");
  }
  if (!values.length || values.every(value => typeof value === "boolean")) return undefined;
  return values.sort(compareLiteral);
}
function compareLiteral(a: Literal, b: Literal): number {
  return typeof a === typeof b ? (a < b ? -1 : a > b ? 1 : 0) : typeof a < typeof b ? -1 : 1;
}

function signature(sig: Sig): Signature {
  const params = sig.getParameters().map((param, index) => {
    const declared = param.valueDeclaration?.resolve() as { questionToken?: unknown; initializer?: unknown; dotDotDotToken?: unknown } | undefined;
    const out: Param = { name: param.name, type: text(checker.getParameterType(sig, index)) };
    if (declared?.questionToken || declared?.initializer) out.optional = true;
    if (declared?.dotDotDotToken) { out.rest = true; out.type = text(checker.getTypeOfSymbol(param)); }
    return out;
  });
  return { params, returns: text(checker.getReturnTypeOfSignature(sig)) };
}
const callSignatures = (type: Type) => checker.getSignaturesOfType(type, SignatureKind.Call);

/** The interface, type alias or class a property is declared in (`abbr` for an inline `{ title }`). */
function declaredIn(prop: Sym): string {
  let node = prop.declarations[0]?.resolve()?.parent as { kind: number; name?: { text?: string }; parent?: unknown } | undefined;
  let named: string | undefined;
  while (node) {
    if (node.kind === SyntaxKind.InterfaceDeclaration || node.kind === SyntaxKind.TypeAliasDeclaration || node.kind === SyntaxKind.ClassDeclaration) return node.name?.text ?? "?";
    if (!named && node.name?.text) named = node.name.text;
    if (node.kind === SyntaxKind.SourceFile) break;
    node = node.parent as typeof node;
  }
  return named ?? "?";
}

function propKind(name: string, type: Type): PropInfo["kind"] {
  if (name === "key" || name === "ref" || name === "children" || name === "style") return name;
  if (name === "aria" || name.startsWith("aria-")) return "aria";
  if (callSignatures(type).length) return /^on[A-Z]/.test(name) ? "event" : "callback";
  return "value";
}

const events: Inventory["events"] = {};
const payloads: Inventory["payloads"] = {};
function payload(type: Type): void {
  const name = text(type);
  if (payloads[name] || !(type.flags & TypeFlags.Object) || callSignatures(type).length || checker.isArrayLikeType(type)) return;
  const fields: Record<string, string> = {};
  payloads[name] = fields;
  for (const field of checker.getPropertiesOfType(type)) {
    const fieldType = checker.getTypeOfSymbol(field);
    fields[field.name + (field.flags & SymbolFlags.Optional ? "?" : "")] = text(fieldType && (field.flags & SymbolFlags.Optional ? nonNull(fieldType) : fieldType));
  }
}

function surface(owner: string, propsType: Type | undefined, source: string): Surface {
  const props: Record<string, PropInfo> = {};
  if (!propsType) return { source, propsType: "{}", props };
  const symbols = checker.getPropertiesOfType(propsType);
  const types = checker.getTypeOfSymbol(symbols);
  symbols.forEach((prop, index) => {
    const raw = types[index];
    const optional = (prop.flags & SymbolFlags.Optional) !== 0;
    const type = raw ? (optional ? nonNull(raw) : raw) : undefined;
    const info: PropInfo = { type: text(type), kind: type ? propKind(prop.name, type) : "value", from: declaredIn(prop) };
    if (!optional) info.required = true;
    const values = type && literals(type);
    if (values) info.values = values;
    if (type && (info.kind === "event" || info.kind === "callback")) {
      const sigs = callSignatures(type);
      info.signature = signature(sigs[0]!);
      if (info.kind === "event") {
        const entry = events[prop.name] ??= { signatures: [], usedBy: [] };
        const shown = text(type);
        if (!entry.signatures.includes(shown)) entry.signatures.push(shown);
        entry.usedBy.push(owner);
        sigs[0]!.getParameters().forEach((_, i) => { const t = checker.getParameterType(sigs[0]!, i); if (t) payload(nonNull(t)); });
      }
    }
    props[prop.name] = info;
  });
  return { source, propsType: text(propsType), props };
}

// Intrinsic elements.
const runtime = checker.getSymbolAtLocation(sourceFile("packages/core/src/jsx-runtime.ts"))!;
const jsxNamespace = checker.getExportsOfModule(runtime).find(symbol => symbol.name === "JSX")!;
const intrinsic = checker.getDeclaredTypeOfSymbol(jsxNamespace.getExports().get("IntrinsicElements" as never)!);
const elementType = checker.getDeclaredTypeOfSymbol(jsxNamespace.getExports().get("Element" as never)!);
const elements: Inventory["elements"] = {};
for (const element of checker.getPropertiesOfType(intrinsic)) {
  elements[element.name] = surface(`<${element.name}>`, checker.getTypeOfSymbol(element), "packages/core/src/jsx-runtime.ts");
}

// index.ts's exports.
const index = checker.getSymbolAtLocation(sourceFile("packages/core/src/index.ts"))!;
const components: Inventory["components"] = {};
const functions: Inventory["functions"] = {};
const classes: Inventory["classes"] = {};
const values: Inventory["values"] = {};
const types: string[] = [];
for (const exported of checker.getExportsOfModule(index)) {
  const target = exported.flags & SymbolFlags.Alias ? checker.getAliasedSymbol(exported) : exported;
  const source = target.valueDeclaration ? repoPath(target.valueDeclaration.path) : target.declarations[0] ? repoPath(target.declarations[0].path) : "?";
  if (!(target.flags & SymbolFlags.Value)) { types.push(exported.name); continue; }
  const type = checker.getTypeOfSymbol(target);
  if (!type) continue;
  if (target.flags & SymbolFlags.Class) {
    const instance = checker.getDeclaredTypeOfSymbol(target);
    const members = new Set(checker.getPropertiesOfType(instance).map(member => member.name).filter(name => !name.startsWith("#") && !name.startsWith("__")));
    for (const member of checker.getPropertiesOfType(type)) if (member.name !== "prototype" && !member.name.startsWith("__#")) members.add("static " + member.name);
    classes[exported.name] = { source, members: [...members].sort() };
    continue;
  }
  const sigs = callSignatures(type);
  const isComponent = /^[A-Z]/.test(exported.name) && sigs.length > 0 && sigs.every(sig => {
    const returns = checker.getReturnTypeOfSignature(sig);
    return sig.getParameters().length <= 1 && !!returns && checker.isTypeAssignableTo(returns, elementType);
  });
  if (isComponent) {
    const sig = sigs[0]!;
    const props = sig.getParameters().length ? checker.getParameterType(sig, 0) : undefined;
    components[exported.name] = surface(exported.name, props, source);
  } else if (sigs.length) {
    functions[exported.name] = { source, signatures: sigs.map(signature) };
  } else {
    values[exported.name] = { source, type: text(type) };
  }
}

// AppHandle (createApp's and render's handle).
const appTypes = checker.getSymbolAtLocation(sourceFile("packages/core/src/app/types.ts"))!;
const handleSymbol = checker.getExportsOfModule(appTypes).find(symbol => symbol.name === "AppHandle")!;
const appHandle: Inventory["appHandle"] = {};
for (const member of checker.getPropertiesOfType(checker.getDeclaredTypeOfSymbol(handleSymbol))) {
  const raw = checker.getTypeOfSymbol(member);
  const optional = (member.flags & SymbolFlags.Optional) !== 0;
  const type = raw && (optional ? nonNull(raw) : raw);
  const sigs = type ? callSignatures(type) : [];
  const entry: Inventory["appHandle"][string] = { kind: sigs.length ? "method" : "property", type: text(type) };
  if (optional) entry.optional = true;
  if (sigs.length) entry.signatures = sigs.map(signature);
  appHandle[member.name] = entry;
}
// AppOptions (createApp's second argument).
const optionsSymbol = checker.getAliasedSymbol(checker.getExportsOfModule(index).find(symbol => symbol.name === "AppOptions")!);
const appOptions = surface("AppOptions", checker.getDeclaredTypeOfSymbol(optionsSymbol), repoPath(optionsSymbol.declarations[0]!.path)).props;
close();

for (const entry of Object.values(events)) { entry.signatures.sort(); entry.usedBy.sort(); }
const propCount = (record: Record<string, Surface>) => Object.values(record).reduce((sum, item) => sum + Object.keys(item.props).length, 0);
const inventory: Inventory = {
  elements, components, events, payloads, appHandle, appOptions, functions, classes, values, types: types.sort(),
  counts: {
    elements: Object.keys(elements).length, elementProps: propCount(elements),
    components: Object.keys(components).length, componentProps: propCount(components),
    events: Object.keys(events).length, appHandle: Object.keys(appHandle).length, appOptions: Object.keys(appOptions).length,
    functions: Object.keys(functions).length, classes: Object.keys(classes).length, values: Object.keys(values).length, types: types.length,
  },
};
const json = stableJson(inventory, 4);
if (check) {
  const current = existsSync(OUT) ? readFileSync(OUT, "utf8") : "";
  if (current.replaceAll("\r\n", "\n") !== json) {
    console.error("rust/parity/inventory.json is stale: run `bun rust/parity/inventory.ts`");
    process.exit(1);
  }
  console.log("inventory.json is up to date", JSON.stringify(inventory.counts));
} else {
  writeFileSync(OUT, json);
  console.log("wrote rust/parity/inventory.json", JSON.stringify(inventory.counts));
}
