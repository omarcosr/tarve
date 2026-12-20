// Regenerates package.json `tarve.android.libraries`: the Play Billing Library's transitive
// closure from Google's Maven repository and Maven Central (the highest version of each module
// wins, as Gradle resolves), every artifact pinned by its sha256. `tarve build --target android`
// downloads exactly that list and nothing else, and merges the libraries' manifests.
//
//   bun plugins/purchases/scripts/android-libraries.ts [billing version]
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { MAVEN_REPOSITORIES, mavenPath } from "../../../packages/core/android-libraries";
import { cacheRoot } from "../../../packages/core/node-target";
import { compareMavenVersions } from "../../../packages/core/plugins-build";

const BILLING = `com.android.billingclient:billing:${(import.meta.main && process.argv[2]) || "8.3.0"}`;

interface Module { group: string; artifact: string; version: string }
interface Resolved extends Module { packaging: "aar" | "jar" | "pom"; dependencies: Module[] }

const key = (module: Pick<Module, "group" | "artifact">) => `${module.group}:${module.artifact}`;

async function download(module: Module, extension: string): Promise<Uint8Array | undefined> {
  const path = mavenPath(`${key(module)}:${module.version}@${extension}`);
  const cached = join(cacheRoot(), "maven-closure", ...path.split("/"));
  if (existsSync(cached)) return readFileSync(cached);
  for (const repository of MAVEN_REPOSITORIES) {
    const response = await fetch(`${repository}/${path}`);
    if (response.status === 404) continue;
    if (!response.ok) throw new Error(`${repository}/${path}: HTTP ${response.status}`);
    const bytes = new Uint8Array(await response.arrayBuffer());
    mkdirSync(resolve(cached, ".."), { recursive: true });
    writeFileSync(cached, bytes);
    return bytes;
  }
  return undefined;
}

const tag = (xml: string, name: string) => new RegExp(`<${name}>\\s*([^<]*?)\\s*</${name}>`).exec(xml)?.[1];

async function pom(module: Module): Promise<{ xml: string; properties: Map<string, string> }> {
  const bytes = await download(module, "pom");
  if (!bytes) throw new Error(`No POM for ${key(module)}:${module.version}`);
  const xml = new TextDecoder().decode(bytes).replace(/<!--[\s\S]*?-->/g, "");
  const properties = new Map<string, string>();
  const parent = /<parent>([\s\S]*?)<\/parent>/.exec(xml)?.[1];
  if (parent) {
    const inherited = await pom({ group: tag(parent, "groupId")!, artifact: tag(parent, "artifactId")!, version: tag(parent, "version")! });
    for (const [name, value] of inherited.properties) properties.set(name, value);
  }
  for (const match of (/<properties>([\s\S]*?)<\/properties>/.exec(xml)?.[1] ?? "").matchAll(/<([\w.-]+)>([^<]*)<\/\1>/g)) properties.set(match[1]!, match[2]!.trim());
  properties.set("project.version", module.version);
  return { xml, properties };
}

async function resolveModule(module: Module): Promise<Resolved> {
  const { xml, properties } = await pom(module);
  const expand = (value: string) => value.replace(/\$\{([^}]+)\}/g, (_, name: string) => {
    const found = properties.get(name);
    if (found === undefined) throw new Error(`${key(module)}: unknown property \${${name}}`);
    return found;
  });
  const body = xml.replace(/<dependencyManagement>[\s\S]*?<\/dependencyManagement>/g, "");
  const list = /<dependencies>([\s\S]*?)<\/dependencies>/.exec(body)?.[1] ?? "";
  const dependencies: Module[] = [];
  for (const [, dependency] of list.matchAll(/<dependency>([\s\S]*?)<\/dependency>/g)) {
    const scope = tag(dependency!, "scope") ?? "compile";
    if (!["compile", "runtime"].includes(scope) || tag(dependency!, "optional") === "true") continue;
    let version = expand(tag(dependency!, "version") ?? "");
    const exact = /^\[([^,\]]+)\]$/.exec(version);
    if (exact) version = exact[1]!;
    if (!version || /[[\](),]/.test(version)) throw new Error(`${key(module)}: dependency ${tag(dependency!, "artifactId")} has version "${version}", which this script does not resolve`);
    dependencies.push({ group: expand(tag(dependency!, "groupId")!), artifact: expand(tag(dependency!, "artifactId")!), version });
  }
  const packaging = (tag(body.replace(/<parent>[\s\S]*?<\/parent>/, "").replace(/<dependencies>[\s\S]*?<\/dependencies>/g, ""), "packaging") ?? "jar") as string;
  return { ...module, packaging: packaging === "aar" ? "aar" : packaging === "pom" ? "pom" : "jar", dependencies };
}

/** Every module the roots need, the highest requested version of each (Gradle's conflict resolution). */
export async function resolveClosure(roots: Module[]): Promise<Resolved[]> {
  const chosen = new Map<string, Resolved>();
  const queue = [...roots];
  while (queue.length) {
    const module = queue.shift()!;
    const current = chosen.get(key(module));
    if (current && compareMavenVersions(current.version, module.version) >= 0) continue;
    const resolved = await resolveModule(module);
    chosen.set(key(module), resolved);
    queue.push(...resolved.dependencies);
  }
  // A module only a since-replaced version asked for is dropped.
  const needed = new Set<string>();
  const visit = (module: Module) => {
    if (needed.has(key(module))) return;
    needed.add(key(module));
    for (const dependency of chosen.get(key(module))!.dependencies) visit(dependency);
  };
  roots.forEach(visit);
  return [...chosen.values()].filter(module => needed.has(key(module))).sort((a, b) => key(a).localeCompare(key(b)));
}

// ---- package.json --------------------------------------------------------------------------

export interface AndroidLibrary { maven: string; sha256: string }

async function main(): Promise<void> {
  const [group, artifact, version] = BILLING.split(":") as [string, string, string];
  const closure = await resolveClosure([{ group, artifact, version }]);
  const libraries: AndroidLibrary[] = [];
  for (const module of closure) {
    if (module.packaging === "pom") continue;
    let extension: "aar" | "jar" = module.packaging;
    let bytes = await download(module, extension);
    if (!bytes && extension === "jar") bytes = await download(module, extension = "aar");
    if (!bytes) throw new Error(`No .${extension} for ${key(module)}:${module.version}`);
    libraries.push({ maven: `${key(module)}:${module.version}@${extension}`, sha256: createHash("sha256").update(bytes).digest("hex") });
  }
  const path = join(import.meta.dirname, "..", "package.json");
  const pkg = JSON.parse(readFileSync(path, "utf8")) as { tarve: { android: Record<string, unknown> } };
  pkg.tarve.android = { ...pkg.tarve.android, libraries };
  writeFileSync(path, `${JSON.stringify(pkg, null, 2)}\n`);
  console.log(`${libraries.length} libraries`);
}

if (import.meta.main) await main();
