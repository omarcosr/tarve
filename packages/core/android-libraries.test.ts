import { afterAll, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { androidManifest } from "./android-build";
import { aarManifest, androidLibraryParts, mavenArtifact, mavenPath, mergeApplicationEntries, parseXml, serializeXml } from "./android-libraries";
import { writeZip, zipEntry } from "./android-zip";
import { androidPluginManifest } from "./plugins-build";

const directory = mkdtempSync(join(tmpdir(), "tarve-android-libraries-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
const text = (value: string) => new TextEncoder().encode(value);

/** An .aar as Gradle writes one: a manifest with tools: directives, classes.jar, resources. */
const MESSAGING_MANIFEST = `<?xml version="1.0" encoding="utf-8"?>
<!-- Licensed under the Apache License -->
<manifest xmlns:android="http://schemas.android.com/apk/res/android" xmlns:tools="http://schemas.android.com/tools"
    package="com.example.messaging" >
    <uses-sdk android:minSdkVersion="21" />
    <uses-permission android:name="android.permission.WAKE_LOCK" />
    <uses-permission android:name="com.google.android.c2dm.permission.RECEIVE" />
    <queries><package android:name="com.google.android.gms" /></queries>
    <application>
        <!-- The SDK's own service -->
        <service android:name="com.example.messaging.Service" android:exported="false" tools:targetApi="26">
            <intent-filter android:priority="-500" ><action android:name="com.example.MESSAGING_EVENT" /></intent-filter>
        </service>
        <service android:name="com.google.firebase.components.ComponentDiscoveryService" android:exported="false" >
            <meta-data android:name="com.google.firebase.components:com.example.messaging.Registrar" android:value="com.google.firebase.components.ComponentRegistrar" />
        </service>
        <provider android:name="com.example.Init" android:authorities="\${applicationId}.exampleinit" android:exported="false" />
        <activity android:name="com.example.Removed" tools:node="remove" />
    </application>
</manifest>
`;
const COMMON_MANIFEST = `<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="com.example.common">
  <application>
    <service android:name="com.google.firebase.components.ComponentDiscoveryService" android:exported="false">
      <meta-data android:name="com.google.firebase.components:com.example.common.Registrar" android:value="com.google.firebase.components.ComponentRegistrar"/>
    </service>
  </application>
</manifest>`;

function aar(name: string, manifest: string, extra: Record<string, string> = {}): Uint8Array {
  const bytes = writeZip([
    zipEntry("AndroidManifest.xml", text(manifest), true),
    zipEntry("classes.jar", text(`${name} classes`), false),
    ...Object.entries(extra).map(([path, content]) => zipEntry(path, text(content), true)),
  ], () => 1);
  writeFileSync(join(directory, `${name}.aar`), bytes);
  return bytes;
}

describe("Android libraries of plugins", () => {
  test("XML round-trips: comments and the prolog go, values and text stay as written", () => {
    const root = parseXml(`<?xml version="1.0"?><!-- c --><a x='say "hi"' y="1&amp;2"><b/>text &#x41;<![CDATA[<raw>]]><!-- inside --></a>`);
    expect(serializeXml(root)).toBe('<a x="say &quot;hi&quot;" y="1&amp;2"><b/>text &#x41;&#60;raw&#62;</a>');
    expect(() => parseXml("<a><b></a>")).toThrow("mismatched");
    expect(() => parseXml("<a/><b/>")).toThrow("after the root");
  });

  test("an .aar's manifest splits into permissions, manifest elements and components, without tools: directives", () => {
    const split = aarManifest(MESSAGING_MANIFEST);
    expect(split.package).toBe("com.example.messaging");
    expect(split.permissions).toEqual(["android.permission.WAKE_LOCK", "com.google.android.c2dm.permission.RECEIVE"]);
    expect(split.manifest).toEqual(['<queries><package android:name="com.google.android.gms"/></queries>']);
    expect(split.application).toEqual([
      '<service android:name="com.example.messaging.Service" android:exported="false"><intent-filter android:priority="-500"><action android:name="com.example.MESSAGING_EVENT"/></intent-filter></service>',
      '<service android:name="com.google.firebase.components.ComponentDiscoveryService" android:exported="false"><meta-data android:name="com.google.firebase.components:com.example.messaging.Registrar" android:value="com.google.firebase.components.ComponentRegistrar"/></service>',
      '<provider android:name="com.example.Init" android:authorities="${applicationId}.exampleinit" android:exported="false"/>',
    ]);
    expect(() => aarManifest("<manifest/>")).toThrow("package");
  });

  test("components named alike merge into one with every library's children", () => {
    const merged = mergeApplicationEntries([...aarManifest(MESSAGING_MANIFEST).application, ...aarManifest(COMMON_MANIFEST).application, '<meta-data android:name="k" android:value="v"/>', '<meta-data android:name="k" android:value="v"/>']);
    const discovery = merged.filter(entry => entry.includes("ComponentDiscoveryService"));
    expect(discovery).toHaveLength(1);
    expect(discovery[0]).toContain("com.example.messaging.Registrar");
    expect(discovery[0]).toContain("com.example.common.Registrar");
    expect(merged.filter(entry => entry.startsWith("<meta-data"))).toHaveLength(1);
    expect(merged).toHaveLength(4);
  });

  test("the app's manifest takes ${applicationId} as its package name", () => {
    const manifest = androidManifest({ packageName: "dev.tarve.pushsmoke", label: "A", versionCode: 1, versionName: "1", icon: false, applicationEntries: ['<provider android:name="x.Init" android:authorities="${applicationId}.init" android:exported="false"/>'] });
    expect(manifest).toContain('android:authorities="dev.tarve.pushsmoke.init"');
    expect(manifest).not.toContain("${applicationId}");
  });

  test("libraries unpack: jars to compile and pack, an .aar's resources under its package, its manifest merged", async () => {
    aar("messaging", MESSAGING_MANIFEST, { "res/values/values.xml": "<resources><string name=\"x\">x</string></resources>", "libs/extra.jar": "extra", "R.txt": "int string x 0x0" });
    aar("common", COMMON_MANIFEST);
    writeFileSync(join(directory, "plain.jar"), "plain");
    const temporary = join(directory, "build");
    const parts = await androidLibraryParts([{ path: join(directory, "messaging.aar") }, { path: join(directory, "common.aar") }, { path: join(directory, "plain.jar") }], temporary);
    expect(parts.jars.map(jar => readFileSync(jar, "utf8"))).toEqual(["messaging classes", "extra", "common classes", "plain"]);
    expect(parts.resources).toEqual([{ directory: join(temporary, "aar", "0", "res"), package: "com.example.messaging" }]);
    expect(readFileSync(join(parts.resources[0]!.directory, "values", "values.xml"), "utf8")).toContain("<string name=\"x\">");
    expect(existsSync(join(temporary, "aar", "0", "R.txt"))).toBe(false);
    expect(parts.permissions).toEqual(["android.permission.WAKE_LOCK", "com.google.android.c2dm.permission.RECEIVE"]);
    expect(parts.application).toHaveLength(4);
  });

  test("Maven artifacts download once into the cache and must match their pinned sha256", async () => {
    const bytes = aar("served", COMMON_MANIFEST);
    const coordinate = "com.example:served:1.2.3@aar";
    let requests = 0;
    const server = Bun.serve({
      port: 0,
      fetch(request) {
        requests++;
        return new URL(request.url).pathname === `/maven/${mavenPath(coordinate)}` ? new Response(new Uint8Array(bytes)) : new Response("missing", { status: 404 });
      },
    });
    const cache = process.env.TARVE_CACHE_DIR;
    process.env.TARVE_CACHE_DIR = join(directory, "cache");
    try {
      expect(mavenPath(coordinate)).toBe("com/example/served/1.2.3/served-1.2.3.aar");
      expect(mavenPath("org.example:lib:2.0")).toBe("org/example/lib/2.0/lib-2.0.jar");
      const repositories = [`http://127.0.0.1:${server.port}/empty`, `http://127.0.0.1:${server.port}/maven`];
      const path = await mavenArtifact(coordinate, sha256(bytes), repositories);
      expect(sha256(readFileSync(path))).toBe(sha256(bytes));
      expect(path.startsWith(join(directory, "cache", "maven", sha256(bytes)))).toBe(true);
      expect(requests).toBe(2);
      expect(await mavenArtifact(coordinate, sha256(bytes), repositories)).toBe(path);
      expect(requests).toBe(2);
      await expect(mavenArtifact(coordinate, "0".repeat(64), repositories)).rejects.toThrow("not the 0000");
      await expect(mavenArtifact("com.example:absent:1@aar", "1".repeat(64), repositories)).rejects.toThrow("HTTP 404");
    } finally {
      if (cache === undefined) delete process.env.TARVE_CACHE_DIR; else process.env.TARVE_CACHE_DIR = cache;
      server.stop(true);
    }
  });

  test("plugins declare Java sources and libraries; one artifact at two versions is refused", () => {
    const app = join(directory, "app");
    const plugin = (name: string, android: object) => {
      mkdirSync(join(app, "node_modules", name), { recursive: true });
      writeFileSync(join(app, "node_modules", name, "package.json"), JSON.stringify({ name, version: "1.0.0", tarve: { plugin: "./index.js", android } }));
    };
    mkdirSync(app, { recursive: true });
    writeFileSync(join(app, "package.json"), JSON.stringify({ name: "app", dependencies: { push: "1", maps: "1" } }));
    const firebase = { maven: "com.google.firebase:firebase-messaging:24.1.2@aar", sha256: "a".repeat(64) };
    plugin("push", { java: ["./android/java"], libraries: [firebase, { path: "./libs/extra.jar" }] });
    plugin("maps", { libraries: [firebase] });
    const merged = androidPluginManifest(join(app, "app.tsx"));
    expect(merged.java).toEqual([join(app, "node_modules", "push", "android", "java")]);
    expect(merged.libraries).toEqual([firebase, { path: join(app, "node_modules", "push", "libs", "extra.jar") }]);
    plugin("maps", { libraries: [{ ...firebase, maven: "com.google.firebase:firebase-messaging:25.0.0@aar" }] });
    expect(() => androidPluginManifest(join(app, "app.tsx"))).toThrow("must agree on one");
    plugin("maps", { libraries: [{ maven: "not a coordinate", sha256: "a".repeat(64) }] });
    expect(() => androidPluginManifest(join(app, "app.tsx"))).toThrow("group:artifact:version");
    plugin("maps", { libraries: [{ path: "./x.so" }] });
    expect(() => androidPluginManifest(join(app, "app.tsx"))).toThrow(".aar or a .jar");
  });
});
