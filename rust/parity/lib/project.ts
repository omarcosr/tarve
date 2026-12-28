// Opens @tarve/core (and the fixture sources) as a TypeScript project through the compiler API of
// the repository's own `typescript` (7.x: `typescript/unstable/sync`, a checker in a tsgo child).
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { pathToFileURL } from "node:url";

export const ROOT = resolve(import.meta.dirname, "..", "..", "..");
export const PARITY = resolve(import.meta.dirname, "..");
const CACHE = join(PARITY, ".cache");

/** The node_modules holding `typescript`: the checkout's own, else `TARVE_NODE_MODULES` (read only). */
export function nodeModules(): string {
  try {
    const entry = Bun.fileURLToPath(import.meta.resolve("typescript/unstable/sync"));
    return entry.slice(0, entry.toLowerCase().lastIndexOf("node_modules") + "node_modules".length);
  } catch {}
  const given = process.env.TARVE_NODE_MODULES;
  if (given && existsSync(join(given, "typescript", "package.json"))) return resolve(given);
  throw new Error("typescript 7.x (the repository's devDependency) was not found: run `bun install`, or set TARVE_NODE_MODULES to a node_modules that holds it");
}

export type Api = typeof import("typescript/unstable/sync");
export type Ast = typeof import("typescript/unstable/ast");

export async function loadApi(): Promise<{ api: Api; ast: Ast; modules: string }> {
  const modules = nodeModules();
  const version = JSON.parse(readFileSync(join(modules, "typescript", "package.json"), "utf8")).version as string;
  if (!version.startsWith("7.")) throw new Error(`typescript ${version} in ${modules}: the parity tools need 7.x (typescript/unstable/sync)`);
  const api = await import(pathToFileURL(join(modules, "typescript", "dist", "api", "sync", "api.js")).href) as Api;
  const ast = await import(pathToFileURL(join(modules, "typescript", "dist", "ast", "index.js")).href) as Ast;
  return { api, ast, modules };
}

const listings = new Map<string, string[]>();
/** Forward slashes, relative to the repository, in the case on disk (the compiler lower-cases paths on Windows). */
export function repoPath(file: string): string {
  const rel = relative(ROOT.toLowerCase(), resolve(file).toLowerCase()).replaceAll("\\", "/");
  let at = ROOT;
  const out: string[] = [];
  for (const part of rel.split("/")) {
    let entries = listings.get(at);
    if (!entries) listings.set(at, entries = existsSync(at) ? readdirSync(at) : []);
    const found = entries.find(entry => entry.toLowerCase() === part) ?? part;
    out.push(found);
    at = join(at, found);
  }
  return out.join("/");
}

/**
 * A tsconfig extending the repository's: the core entry points plus `files`, the type roots of the
 * node_modules that gave `typescript` (so every checkout sees the same lib and Bun types).
 */
export function writeTsconfig(files: string[], modules: string): string {
  mkdirSync(CACHE, { recursive: true });
  const config = {
    extends: relative(CACHE, join(ROOT, "tsconfig.json")).replaceAll("\\", "/"),
    compilerOptions: { typeRoots: [join(modules, "@types").replaceAll("\\", "/")], types: ["bun"], noUnusedLocals: false, noUnusedParameters: false },
    include: [],
    files: [
      "packages/core/src/index.ts", "packages/core/src/jsx-runtime.ts", "packages/core/src/app/types.ts",
      ...files.map(file => relative(ROOT, file).replaceAll("\\", "/")),
    ].map(file => relative(CACHE, join(ROOT, file)).replaceAll("\\", "/")),
  };
  const path = join(CACHE, "tsconfig.json");
  writeFileSync(path, JSON.stringify(config, null, 2) + "\n");
  return path;
}

export async function openProject(files: string[] = []) {
  const { api, ast, modules } = await loadApi();
  const config = writeTsconfig(files, modules);
  const client = new api.API({ cwd: ROOT });
  const snapshot = client.updateSnapshot({ openProjects: [config] });
  const project = snapshot.getProjects().find(p => resolve(p.configFileName).toLowerCase() === config.toLowerCase()) ?? snapshot.getProjects()[0];
  if (!project) throw new Error("the compiler opened no project for " + config);
  const sourceFile = (file: string) => {
    const source = project.program.getSourceFile(resolve(ROOT, file).replaceAll("\\", "/"));
    if (!source) throw new Error("not in the program: " + file);
    return source;
  };
  return { api, ast, client, project, checker: project.checker, sourceFile, close: () => client.close() };
}

export function ensureDir(file: string): void {
  mkdirSync(dirname(file), { recursive: true });
}
