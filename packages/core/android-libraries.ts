/**
 * Android libraries plugins bring into an APK (package.json `tarve.android.libraries`): Maven
 * artifacts, downloaded once into the Tarve cache and checked against their sha256, or local
 * files. A .jar is compiled against and packed; an .aar also brings its resources (compiled and
 * linked with the app's, with an R class for its package) and its manifest (permissions, elements
 * for `<manifest>`, components for `<application>`), merged as Gradle's manifest merger does for
 * the parts an app's build needs: components named alike are one, their children together.
 */
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { inflateRawSync } from "node:zlib";
import { readZip } from "./android-zip";
import { cacheRoot } from "./node-target";
import type { PluginAndroidLibrary } from "./plugins-build";

export interface XmlElement { name: string; attributes: [string, string][]; children: (XmlElement | string)[] }

/**
 * The root element of an XML document (an .aar's AndroidManifest.xml, a plugin's manifest
 * entry). Comments, processing instructions and the doctype are dropped; attribute values and
 * text are kept as written (entities unexpanded), so serializing gives them back unchanged.
 */
export function parseXml(text: string): XmlElement {
  let at = 0;
  const fail = (what: string): never => { throw new Error(`XML: ${what} at offset ${at}`); };
  const skipMisc = () => {
    for (;;) {
      while (/\s/.test(text[at] ?? "")) at++;
      if (text.startsWith("<!--", at)) at = text.indexOf("-->", at) < 0 ? fail("unclosed comment") : text.indexOf("-->", at) + 3;
      else if (text.startsWith("<?", at)) at = text.indexOf("?>", at) < 0 ? fail("unclosed processing instruction") : text.indexOf("?>", at) + 2;
      else if (text.startsWith("<!DOCTYPE", at)) at = text.indexOf(">", at) + 1 || fail("unclosed doctype");
      else return;
    }
  };
  const name = (): string => {
    const match = /^[A-Za-z_][\w.:-]*/.exec(text.slice(at, at + 256));
    if (!match) fail("expected a name");
    at += match![0].length;
    return match![0];
  };
  const element = (): XmlElement => {
    if (text[at] !== "<") fail("expected an element");
    at++;
    const node: XmlElement = { name: name(), attributes: [], children: [] };
    for (;;) {
      while (/\s/.test(text[at] ?? "")) at++;
      if (text.startsWith("/>", at)) { at += 2; return node; }
      if (text[at] === ">") { at++; break; }
      const attribute = name();
      while (/\s/.test(text[at] ?? "")) at++;
      if (text[at++] !== "=") fail("expected =");
      while (/\s/.test(text[at] ?? "")) at++;
      const quote = text[at++];
      if (quote !== '"' && quote !== "'") fail("expected a quoted value");
      const end = text.indexOf(quote!, at);
      if (end < 0) fail("unclosed attribute value");
      node.attributes.push([attribute, text.slice(at, end).replaceAll('"', "&quot;")]);
      at = end + 1;
    }
    for (;;) {
      if (at >= text.length) fail(`unclosed <${node.name}>`);
      if (text.startsWith("</", at)) {
        at += 2;
        if (name() !== node.name) fail(`mismatched </…> for <${node.name}>`);
        while (/\s/.test(text[at] ?? "")) at++;
        if (text[at++] !== ">") fail("expected >");
        return node;
      }
      if (text.startsWith("<!--", at)) { at = text.indexOf("-->", at) < 0 ? fail("unclosed comment") : text.indexOf("-->", at) + 3; continue; }
      if (text.startsWith("<![CDATA[", at)) {
        const end = text.indexOf("]]>", at);
        if (end < 0) fail("unclosed CDATA");
        node.children.push(text.slice(at + 9, end).replace(/[<>&]/g, character => `&#${character.charCodeAt(0)};`));
        at = end + 3;
        continue;
      }
      if (text.startsWith("<?", at)) { at = text.indexOf("?>", at) < 0 ? fail("unclosed processing instruction") : text.indexOf("?>", at) + 2; continue; }
      if (text[at] === "<") { node.children.push(element()); continue; }
      const end = text.indexOf("<", at);
      const run = text.slice(at, end < 0 ? text.length : end);
      if (run.trim()) node.children.push(run.trim());
      at += run.length;
    }
  };
  skipMisc();
  const root = element();
  skipMisc();
  if (at < text.length) fail("content after the root element");
  return root;
}

export function serializeXml(node: XmlElement): string {
  const attributes = node.attributes.map(([name, value]) => ` ${name}="${value}"`).join("");
  if (!node.children.length) return `<${node.name}${attributes}/>`;
  return `<${node.name}${attributes}>${node.children.map(child => typeof child === "string" ? child : serializeXml(child)).join("")}</${node.name}>`;
}

const attribute = (node: XmlElement, name: string) => node.attributes.find(([key]) => key === name)?.[1];

/** The element without Gradle's `tools:` merge directives (and their namespace declaration), which aapt2 does not know; undefined for one marked `tools:node="remove"`. */
function withoutTools(node: XmlElement): XmlElement | undefined {
  if (/^remove/.test(attribute(node, "tools:node") ?? "")) return undefined;
  return {
    name: node.name,
    attributes: node.attributes.filter(([name]) => !name.startsWith("tools:") && name !== "xmlns:tools"),
    children: node.children.flatMap<XmlElement | string>(child => typeof child === "string" ? [child] : withoutTools(child) ?? []),
  };
}

/**
 * Application entries merged: components with the same tag and `android:name` become one, with
 * every child they bring (Firebase's ComponentDiscoveryService, whose registrars each library
 * adds as meta-data); repeated entries are kept once.
 */
export function mergeApplicationEntries(entries: readonly string[]): string[] {
  const merged: XmlElement[] = [];
  const named = new Map<string, XmlElement>();
  const seen = new Set<string>();
  for (const entry of entries) {
    const node = withoutTools(parseXml(entry));
    if (!node) continue;
    const name = attribute(node, "android:name");
    const key = name ? `${node.name} ${name}` : undefined;
    const existing = key ? named.get(key) : undefined;
    if (existing) {
      const children = new Set(existing.children.map(child => typeof child === "string" ? child : serializeXml(child)));
      for (const child of node.children) {
        const text = typeof child === "string" ? child : serializeXml(child);
        if (!children.has(text)) { children.add(text); existing.children.push(child); }
      }
      continue;
    }
    const text = serializeXml(node);
    if (seen.has(text)) continue;
    seen.add(text);
    if (key) named.set(key, node);
    merged.push(node);
  }
  return merged.map(serializeXml);
}

/** An .aar's AndroidManifest.xml, split as an app's manifest takes it. */
export function aarManifest(text: string): { package: string; permissions: string[]; manifest: string[]; application: string[] } {
  const root = parseXml(text);
  const pkg = attribute(root, "package");
  if (root.name !== "manifest" || !pkg) throw new Error("not an Android library manifest (<manifest package=…>)");
  const out = { package: pkg, permissions: [] as string[], manifest: [] as string[], application: [] as string[] };
  for (const child of root.children) {
    if (typeof child === "string") continue;
    const node = withoutTools(child);
    if (!node || node.name === "uses-sdk") continue;
    if (node.name === "uses-permission" || node.name === "uses-permission-sdk-23") {
      const name = attribute(node, "android:name");
      if (name) out.permissions.push(name);
    } else if (node.name === "application") {
      for (const component of node.children) if (typeof component !== "string") out.application.push(serializeXml(component));
    } else {
      out.manifest.push(serializeXml(node));
    }
  }
  return out;
}

export const MAVEN_REPOSITORIES = ["https://dl.google.com/dl/android/maven2", "https://repo.maven.apache.org/maven2"];

/** `group:artifact:version[@aar]` → its path in a Maven repository. */
export function mavenPath(coordinate: string): string {
  const [spec, extension = "jar"] = coordinate.split("@");
  const [group, artifact, version] = spec!.split(":");
  return `${group!.replaceAll(".", "/")}/${artifact}/${version}/${artifact}-${version}.${extension}`;
}

/**
 * The artifact's file in the Tarve cache (`<cache>/maven/<sha256>/`), downloaded from the first
 * repository that has it (TARVE_MAVEN_REPOSITORIES, comma-separated, else Google's Maven and
 * Maven Central) and kept only when its sha256 is the one the plugin pinned.
 */
export async function mavenArtifact(coordinate: string, sha256: string, repositories: readonly string[] = process.env.TARVE_MAVEN_REPOSITORIES?.split(",").map(url => url.trim()).filter(Boolean) ?? MAVEN_REPOSITORIES): Promise<string> {
  const path = mavenPath(coordinate);
  const cached = join(cacheRoot(), "maven", sha256, basename(path));
  if (existsSync(cached)) return cached;
  const failures: string[] = [];
  for (const repository of repositories) {
    const url = `${repository.replace(/\/+$/, "")}/${path}`;
    let response: Response;
    try { response = await fetch(url); } catch (error) { failures.push(`${url}: ${(error as Error).message}`); continue; }
    if (!response.ok) { failures.push(`${url}: HTTP ${response.status}`); continue; }
    const bytes = new Uint8Array(await response.arrayBuffer());
    const digest = createHash("sha256").update(bytes).digest("hex");
    if (digest !== sha256) throw new Error(`${coordinate} from ${url} has sha256 ${digest}, not the ${sha256} its plugin pinned.`);
    mkdirSync(dirname(cached), { recursive: true });
    const partial = `${cached}.${process.pid}.partial`;
    writeFileSync(partial, bytes);
    renameSync(partial, cached);
    return cached;
  }
  throw new Error(`Could not download ${coordinate}: ${failures.join("; ")}`);
}

export interface AndroidLibraryParts {
  /** Jars to compile against and pack into classes.dex. */
  jars: string[];
  /** The .aar libraries' resource directories, with the package each one's R class is in. */
  resources: { directory: string; package: string }[];
  permissions: string[];
  manifest: string[];
  application: string[];
}

/** Each library's file (downloaded when it is a Maven artifact), unpacked into `temporary`. */
export async function androidLibraryParts(libraries: readonly PluginAndroidLibrary[], temporary: string): Promise<AndroidLibraryParts> {
  const parts: AndroidLibraryParts = { jars: [], resources: [], permissions: [], manifest: [], application: [] };
  let index = 0;
  for (const library of libraries) {
    const file = "path" in library ? library.path : await mavenArtifact(library.maven, library.sha256);
    if (!existsSync(file)) throw new Error(`Android library not found: ${file}`);
    const name = "path" in library ? file : library.maven;
    if (!/\.aar$/i.test(file)) {
      parts.jars.push(file);
      continue;
    }
    const directory = join(temporary, "aar", String(index++));
    let manifest: string | undefined;
    let resources = false;
    for (const entry of readZip(readFileSync(file))) {
      if (entry.name.endsWith("/")) continue;
      const data = entry.method === 8 ? new Uint8Array(inflateRawSync(entry.data)) : entry.data;
      if (entry.name === "AndroidManifest.xml") manifest = new TextDecoder().decode(data);
      else if (entry.name === "classes.jar" || /^libs\/[^/]+\.jar$/.test(entry.name) || entry.name.startsWith("res/")) {
        const target = join(directory, ...entry.name.split("/"));
        if (!target.startsWith(directory)) throw new Error(`${name}: an entry leaves the library (${entry.name})`);
        mkdirSync(dirname(target), { recursive: true });
        writeFileSync(target, data);
        if (entry.name.endsWith(".jar")) parts.jars.push(target);
        else resources = true;
      }
    }
    if (!manifest) throw new Error(`${name}: an .aar without AndroidManifest.xml`);
    let split: ReturnType<typeof aarManifest>;
    try { split = aarManifest(manifest); } catch (error) { throw new Error(`${name}: ${(error as Error).message}`); }
    if (resources) parts.resources.push({ directory: join(directory, "res"), package: split.package });
    for (const key of ["permissions", "manifest", "application"] as const) {
      for (const item of split[key]) if (!parts[key].includes(item)) parts[key].push(item);
    }
  }
  return parts;
}
