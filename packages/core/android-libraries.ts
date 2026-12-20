/**
 * Android libraries plugins bring into an APK (package.json `tarve.android.libraries`): Maven
 * artifacts, downloaded once into the Tarve cache and checked against their pinned sha256, or
 * files inside the plugin. A .jar is compiled against and packed; an .aar also brings its
 * resources (compiled and linked as overlays of the app's, with an R class for its package), its
 * assets and its native libraries for the APK's ABIs, and its manifest, merged as Gradle's
 * manifest merger does for what an app's build needs: permissions, `<manifest>` elements, and
 * components named alike as one, with every library's attributes and children.
 */
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { inflateRawSync } from "node:zlib";
import { readZip, zipEntry, type ZipEntry } from "./android-zip";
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
  const skip = (open: string, close: string) => {
    const end = text.indexOf(close, at);
    at = end < 0 ? fail(`unclosed ${open}`) : end + close.length;
  };
  const skipMisc = () => {
    for (;;) {
      while (/\s/.test(text[at] ?? "")) at++;
      if (text.startsWith("<!--", at)) skip("comment", "-->");
      else if (text.startsWith("<?", at)) skip("processing instruction", "?>");
      else if (text.startsWith("<!DOCTYPE", at)) skip("doctype", ">");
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
      if (text.startsWith("<!--", at)) { skip("comment", "-->"); continue; }
      if (text.startsWith("<![CDATA[", at)) {
        const end = text.indexOf("]]>", at);
        if (end < 0) fail("unclosed CDATA");
        node.children.push(text.slice(at + 9, end).replace(/[<>&]/g, character => `&#${character.charCodeAt(0)};`));
        at = end + 3;
        continue;
      }
      if (text.startsWith("<?", at)) { skip("processing instruction", "?>"); continue; }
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

/** The element without Gradle's `tools:` merge directives (and their namespace), which aapt2 does not know; undefined for one marked `tools:node="remove…"`. */
function withoutTools(node: XmlElement): XmlElement | undefined {
  if (/^remove/.test(attribute(node, "tools:node") ?? "")) return undefined;
  return {
    name: node.name,
    attributes: node.attributes.filter(([name]) => !name.startsWith("tools:") && name !== "xmlns:tools"),
    children: node.children.flatMap<XmlElement | string>(child => typeof child === "string" ? [child] : withoutTools(child) ?? []),
  };
}

/** Adds `nodes` to `into`: one with the same tag and android:name as one there merges into it (attributes it lacks added, children merged alike); others are kept once. */
function mergeInto(into: (XmlElement | string)[], nodes: readonly (XmlElement | string)[]): void {
  for (const node of nodes) {
    const name = typeof node === "string" ? undefined : attribute(node, "android:name");
    const same = typeof node !== "string" && name !== undefined
      ? into.find((other): other is XmlElement => typeof other !== "string" && other.name === node.name && attribute(other, "android:name") === name)
      : undefined;
    if (same && typeof node !== "string") {
      for (const pair of node.attributes) if (attribute(same, pair[0]) === undefined) same.attributes.push(pair);
      mergeInto(same.children, node.children);
      continue;
    }
    const text = typeof node === "string" ? node : serializeXml(node);
    if (!into.some(other => (typeof other === "string" ? other : serializeXml(other)) === text)) into.push(node);
  }
}

/**
 * Elements for `<manifest>` or `<application>` merged: components (or any elements) with the
 * same tag and android:name become one, as Firebase's ComponentDiscoveryService whose registrars
 * each library adds as meta-data; repeated elements are kept once.
 */
export function mergeManifestEntries(entries: readonly string[]): string[] {
  const merged: (XmlElement | string)[] = [];
  mergeInto(merged, entries.flatMap(entry => withoutTools(parseXml(entry)) ?? []));
  return merged.map(node => typeof node === "string" ? node : serializeXml(node));
}

/**
 * An .aar's AndroidManifest.xml, split as an app's manifest takes it: its package (its R
 * class's), plain permissions by name, and elements for `<manifest>` (a permission with
 * attributes, as maxSdkVersion, stays an element) and `<application>`.
 */
export function aarManifest(text: string): { package: string; permissions: string[]; manifest: string[]; application: string[] } {
  const root = parseXml(text);
  const pkg = attribute(root, "package");
  if (root.name !== "manifest" || !pkg) throw new Error("not an Android library manifest (<manifest package=…>)");
  const out = { package: pkg, permissions: [] as string[], manifest: [] as string[], application: [] as string[] };
  for (const child of root.children) {
    if (typeof child === "string") continue;
    const node = withoutTools(child);
    if (!node || node.name === "uses-sdk") continue;
    if (node.name === "uses-permission" && node.attributes.length === 1 && attribute(node, "android:name")) out.permissions.push(attribute(node, "android:name")!);
    else if (node.name === "application") for (const component of node.children) { if (typeof component !== "string") out.application.push(serializeXml(component)); }
    else out.manifest.push(serializeXml(node));
  }
  return out;
}

/**
 * `<uses-permission>` elements (a library's, restricted: maxSdkVersion…) whose permission the app
 * also asks for without restriction are dropped: the unrestricted one wins, as with Gradle.
 */
export function withoutGrantedPermissions(entries: readonly string[], permissions: readonly string[]): string[] {
  return entries.filter(entry => {
    if (!entry.startsWith("<uses-permission")) return true;
    const name = attribute(parseXml(entry), "android:name");
    return !name || !permissions.includes(name);
  });
}

export const MAVEN_REPOSITORIES = ["https://dl.google.com/dl/android/maven2", "https://repo.maven.apache.org/maven2"] as const;

/** `group:artifact:version@aar|jar` (plugins-build's mavenCoordinate) → its path in a Maven repository. */
export function mavenPath(coordinate: string): string {
  const [spec, extension = "jar"] = coordinate.split("@");
  const [group, artifact, version] = spec!.split(":") as [string, string, string];
  return `${group.replaceAll(".", "/")}/${artifact}/${version}/${artifact}-${version}.${extension}`;
}

const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");

/**
 * The artifact's file in the Tarve cache (`<cache>/maven/<sha256>/<file>`), checked again when
 * read, else downloaded from the first repository that has it (TARVE_MAVEN_REPOSITORIES, comma-
 * separated mirrors, else Google's Maven and Maven Central) and kept only when its sha256 is the
 * one the plugin pinned.
 */
export async function mavenArtifact(coordinate: string, digest: string, repositories: readonly string[] = process.env.TARVE_MAVEN_REPOSITORIES?.split(",").map(url => url.trim()).filter(Boolean) ?? MAVEN_REPOSITORIES): Promise<string> {
  const path = mavenPath(coordinate);
  const cached = join(cacheRoot(), "maven", digest, basename(path));
  if (existsSync(cached)) {
    if (sha256(readFileSync(cached)) === digest) return cached;
    rmSync(cached, { force: true });
  }
  const failures: string[] = [];
  for (const repository of repositories) {
    const url = `${repository.replace(/\/+$/, "")}/${path}`;
    let response: Response;
    try {
      response = await fetch(url);
    } catch (error) {
      failures.push(`${url}: ${(error as Error).message}`);
      continue;
    }
    if (!response.ok) {
      failures.push(`${url}: HTTP ${response.status}`);
      continue;
    }
    const bytes = new Uint8Array(await response.arrayBuffer());
    const found = sha256(bytes);
    if (found !== digest) throw new Error(`${coordinate} from ${url} has sha256 ${found}, not the ${digest} its plugin pinned.`);
    mkdirSync(dirname(cached), { recursive: true });
    const partial = `${cached}.${process.pid}.partial`;
    writeFileSync(partial, bytes);
    renameSync(partial, cached);
    return cached;
  }
  throw new Error(`Could not download ${coordinate}: ${failures.join("; ")}`);
}

export interface AndroidLibraryParts {
  /** Class jars: javac's classpath and d8's input. */
  jars: string[];
  /** The .aar libraries' resources, compiled by aapt2, linked as overlays. */
  resources: string[];
  /** Packages of the .aar libraries whose code reads an R class (they have resources or an R.txt). */
  rPackages: string[];
  /** assets/ and lib/<abi>/ entries from the .aar libraries. */
  entries: ZipEntry[];
  /** Plain permissions, by name. */
  permissions: string[];
  manifest: string[];
  application: string[];
}

/** `name`, a library's entry, under `directory`; it must not leave it. */
function inside(directory: string, name: string, library: string): string {
  const target = resolve(directory, ...name.split("/"));
  const path = relative(directory, target);
  if (!path || path === ".." || path.startsWith(`..${sep}`) || isAbsolute(path)) throw new Error(`${library}: the entry ${JSON.stringify(name)} leaves the library`);
  return target;
}

/** Each library's file (downloaded when it is a Maven artifact), unpacked into `temporary` for an APK with `abis`. */
export async function androidLibraryParts(libraries: readonly PluginAndroidLibrary[], options: { temporary: string; aapt2: string; abis: readonly string[] }): Promise<AndroidLibraryParts> {
  const parts: AndroidLibraryParts = { jars: [], resources: [], rPackages: [], entries: [], permissions: [], manifest: [], application: [] };
  const manifest: string[] = [];
  const application: string[] = [];
  for (const [index, library] of libraries.entries()) {
    const name = "path" in library ? library.path : library.maven;
    const file = "path" in library ? library.path : await mavenArtifact(library.maven, library.sha256);
    if (!existsSync(file)) throw new Error(`Android library not found: ${file}`);
    const directory = join(options.temporary, "libraries", String(index));
    if (!/\.aar$/i.test(file)) {
      parts.jars.push(file);
      continue;
    }
    let resources = false;
    let symbols = false;
    let text: string | undefined;
    for (const entry of readZip(readFileSync(file))) {
      if (entry.name.endsWith("/")) continue;
      // Every name, written to disk or packed, stays inside: no "..", no absolute path, no Windows separator.
      if (entry.name.includes("\\")) throw new Error(`${name}: the entry ${JSON.stringify(entry.name)} leaves the library`);
      const target = inside(directory, entry.name, name);
      const data = () => entry.method === 8 ? new Uint8Array(inflateRawSync(entry.data)) : entry.data;
      const write = () => {
        mkdirSync(dirname(target), { recursive: true });
        writeFileSync(target, data());
        return target;
      };
      if (entry.name === "classes.jar" || /^libs\/[^/]+\.jar$/.test(entry.name)) parts.jars.push(write());
      else if (entry.name.startsWith("res/")) { write(); resources = true; }
      else if (entry.name === "R.txt") symbols = true;
      else if (entry.name === "AndroidManifest.xml") text = new TextDecoder().decode(data());
      else if (entry.name.startsWith("assets/")) parts.entries.push(zipEntry(entry.name, data(), true));
      else {
        const native = /^jni\/([^/]+)\/([^/]+\.so)$/.exec(entry.name);
        if (native && options.abis.includes(native[1]!)) parts.entries.push(zipEntry(`lib/${native[1]}/${native[2]}`, data(), false));
      }
    }
    if (!text) throw new Error(`${name}: an .aar without AndroidManifest.xml`);
    let split: ReturnType<typeof aarManifest>;
    try { split = aarManifest(text); } catch (error) { throw new Error(`${name}: ${(error as Error).message}`); }
    if (resources) {
      const compiled = join(options.temporary, "libraries", `${index}.zip`);
      try {
        execFileSync(options.aapt2, ["compile", "--legacy", "--dir", join(directory, "res"), "-o", compiled], { stdio: "pipe" });
      } catch (error) {
        throw new Error(`aapt2 compile of ${name} failed: ${String((error as { stderr?: Uint8Array }).stderr ?? error)}`);
      }
      parts.resources.push(compiled);
    }
    if ((symbols || resources) && !parts.rPackages.includes(split.package)) parts.rPackages.push(split.package);
    for (const permission of split.permissions) if (!parts.permissions.includes(permission)) parts.permissions.push(permission);
    manifest.push(...split.manifest);
    application.push(...split.application);
  }
  parts.manifest = mergeManifestEntries(manifest);
  parts.application = mergeManifestEntries(application);
  return parts;
}
