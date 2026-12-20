import { afterAll, describe, expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { androidManifest } from "./android-build";
import { aarManifest, androidLibraryParts, mavenArtifact, mavenPath, mergeManifestEntries, parseXml, serializeXml, withoutGrantedPermissions } from "./android-libraries";
import { writeZip, zipEntry } from "./android-zip";
import { androidPluginManifest } from "./plugins-build";

const directory = mkdtempSync(join(tmpdir(), "tarve-android-libraries-"));
afterAll(() => rmSync(directory, { recursive: true, force: true }));
const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");
const text = (value: string) => new TextEncoder().encode(value);

/** An .aar's manifest as Gradle writes one: tools: directives, a restricted permission, components. */
const MESSAGING_MANIFEST = `<?xml version="1.0" encoding="utf-8"?>
<!-- Licensed under the Apache License -->
<manifest xmlns:android="http://schemas.android.com/apk/res/android" xmlns:tools="http://schemas.android.com/tools"
    package="com.example.messaging" >
    <uses-sdk android:minSdkVersion="21" />
    <uses-permission android:name="android.permission.WAKE_LOCK" />
    <uses-permission android:name="android.permission.GET_ACCOUNTS" android:maxSdkVersion="22" />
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
    <service android:name="com.google.firebase.components.ComponentDiscoveryService" android:directBootAware="true" android:exported="false">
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

/** An app in `app` depending on the plugins `android` (name → its package.json tarve.android). */
function app(name: string, android: Record<string, object>): string {
  const root = join(directory, name);
  for (const [plugin, declared] of Object.entries(android)) {
    mkdirSync(join(root, "node_modules", plugin), { recursive: true });
    writeFileSync(join(root, "node_modules", plugin, "package.json"), JSON.stringify({ name: plugin, version: "1.0.0", tarve: { plugin: "./index.js", android: declared } }));
  }
  writeFileSync(join(root, "package.json"), JSON.stringify({ name, dependencies: Object.fromEntries(Object.keys(android).map(plugin => [plugin, "1"])) }));
  return join(root, "app.tsx");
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
    expect(split.permissions).toEqual(["android.permission.WAKE_LOCK"]);
    expect(split.manifest).toEqual([
      '<uses-permission android:name="android.permission.GET_ACCOUNTS" android:maxSdkVersion="22"/>',
      '<queries><package android:name="com.google.android.gms"/></queries>',
    ]);
    expect(split.application).toEqual([
      '<service android:name="com.example.messaging.Service" android:exported="false"><intent-filter android:priority="-500"><action android:name="com.example.MESSAGING_EVENT"/></intent-filter></service>',
      '<service android:name="com.google.firebase.components.ComponentDiscoveryService" android:exported="false"><meta-data android:name="com.google.firebase.components:com.example.messaging.Registrar" android:value="com.google.firebase.components.ComponentRegistrar"/></service>',
      '<provider android:name="com.example.Init" android:authorities="${applicationId}.exampleinit" android:exported="false"/>',
    ]);
    expect(() => aarManifest("<manifest/>")).toThrow("package");
  });

  test("components named alike merge into one, with every library's attributes and children", () => {
    const merged = mergeManifestEntries([...aarManifest(MESSAGING_MANIFEST).application, ...aarManifest(COMMON_MANIFEST).application, '<meta-data android:name="k" android:value="v"/>', '<meta-data android:name="k" android:value="v"/>']);
    const discovery = merged.filter(entry => entry.includes("ComponentDiscoveryService"));
    expect(discovery).toEqual([
      '<service android:name="com.google.firebase.components.ComponentDiscoveryService" android:exported="false" android:directBootAware="true"><meta-data android:name="com.google.firebase.components:com.example.messaging.Registrar" android:value="com.google.firebase.components.ComponentRegistrar"/><meta-data android:name="com.google.firebase.components:com.example.common.Registrar" android:value="com.google.firebase.components.ComponentRegistrar"/></service>',
    ]);
    expect(merged.filter(entry => entry.startsWith("<meta-data"))).toHaveLength(1);
    expect(merged).toHaveLength(4);
  });

  test("a library's restricted permission gives way to the same permission asked for without restriction", () => {
    const restricted = '<uses-permission android:name="android.permission.GET_ACCOUNTS" android:maxSdkVersion="22"/>';
    expect(withoutGrantedPermissions([restricted, "<queries/>"], ["android.permission.INTERNET"])).toEqual([restricted, "<queries/>"]);
    expect(withoutGrantedPermissions([restricted, "<queries/>"], ["android.permission.GET_ACCOUNTS"])).toEqual(["<queries/>"]);
  });

  test("the app's manifest takes ${applicationId} as its package name, in entries and permissions", () => {
    const manifest = androidManifest({
      packageName: "dev.tarve.shop", label: "A", versionCode: 1, versionName: "1", icon: false,
      permissions: ["${applicationId}.permission.C2D_MESSAGE"],
      applicationEntries: ['<provider android:name="x.Init" android:authorities="${applicationId}.init" android:exported="false"/>'],
    });
    expect(manifest).toContain('android:authorities="dev.tarve.shop.init"');
    expect(manifest).toContain('<uses-permission android:name="dev.tarve.shop.permission.C2D_MESSAGE"');
    expect(manifest).not.toContain("${applicationId}");
  });

  test("libraries unpack: jars to compile and pack, assets and native libraries for the APK's ABIs, R packages, merged manifests", async () => {
    aar("messaging", MESSAGING_MANIFEST, { "libs/extra.jar": "extra", "R.txt": "int string x 0x0", "assets/data.bin": "asset", "jni/x86_64/libfast.so": "x86", "jni/armeabi-v7a/libfast.so": "arm" });
    aar("common", COMMON_MANIFEST);
    writeFileSync(join(directory, "plain.jar"), "plain");
    const temporary = join(directory, "build");
    const parts = await androidLibraryParts([{ path: join(directory, "messaging.aar") }, { path: join(directory, "common.aar") }, { path: join(directory, "plain.jar") }], { temporary, aapt2: "aapt2-unused-without-resources", abis: ["x86_64"] });
    expect(parts.jars.map(jar => readFileSync(jar, "utf8"))).toEqual(["messaging classes", "extra", "common classes", "plain"]);
    expect(parts.entries.map(entry => entry.name)).toEqual(["assets/data.bin", "lib/x86_64/libfast.so"]);
    expect(parts.rPackages).toEqual(["com.example.messaging"]);
    expect(parts.resources).toEqual([]);
    expect(parts.permissions).toEqual(["android.permission.WAKE_LOCK"]);
    expect(parts.manifest).toHaveLength(2);
    expect(parts.application).toHaveLength(3);
  });

  test("no entry of a library leaves the build directory, whatever part of it the entry claims to be", async () => {
    for (const [index, name] of ["res/../../../../escaped.txt", "assets/../../escaped.txt", "libs/../../../escaped.jar", "jni/../../../escaped.so", "../escaped.jar", "res\\..\\..\\..\\escaped.txt", "res\\values\\strings.xml"].entries()) {
      const bytes = writeZip([zipEntry("AndroidManifest.xml", text('<manifest package="e.v"/>'), true), zipEntry(name, text("outside"), false)], () => 1);
      const library = join(directory, `evil-${index}.aar`);
      writeFileSync(library, bytes);
      const outer = join(directory, `outer-${index}`);
      const temporary = join(outer, "a", "b", "c");
      mkdirSync(temporary, { recursive: true });
      await expect(androidLibraryParts([{ path: library }], { temporary, aapt2: "aapt2-unused", abis: ["x86_64"] })).rejects.toThrow("leaves the library");
      for (const escaped of ["escaped.txt", "escaped.jar", "escaped.so"]) {
        for (const at of [outer, join(outer, "a"), join(outer, "a", "b"), temporary, join(temporary, "libraries")]) expect(existsSync(join(at, escaped))).toBe(false);
      }
    }
  });

  test("Maven artifacts download once into a cache by sha256, from the first repository (or mirror) that has them", async () => {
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
    const environment = { cache: process.env.TARVE_CACHE_DIR, mirrors: process.env.TARVE_MAVEN_REPOSITORIES };
    process.env.TARVE_CACHE_DIR = join(directory, "cache");
    try {
      expect(mavenPath(coordinate)).toBe("com/example/served/1.2.3/served-1.2.3.aar");
      expect(mavenPath("org.example:lib:2.0@jar")).toBe("org/example/lib/2.0/lib-2.0.jar");
      // A repository that is down, one without the artifact, then the one that has it.
      const repositories = ["http://127.0.0.1:1/down", `http://127.0.0.1:${server.port}/empty`, `http://127.0.0.1:${server.port}/maven`];
      const path = await mavenArtifact(coordinate, sha256(bytes), repositories);
      expect(path).toBe(join(directory, "cache", "maven", sha256(bytes), "served-1.2.3.aar"));
      expect(sha256(readFileSync(path))).toBe(sha256(bytes));
      expect(requests).toBe(2);
      expect(await mavenArtifact(coordinate, sha256(bytes), repositories)).toBe(path);
      expect(requests).toBe(2);
      // A damaged cache entry is fetched again, here from TARVE_MAVEN_REPOSITORIES.
      writeFileSync(path, "damaged");
      process.env.TARVE_MAVEN_REPOSITORIES = `http://127.0.0.1:${server.port}/maven/`;
      expect(sha256(readFileSync(await mavenArtifact(coordinate, sha256(bytes))))).toBe(sha256(bytes));
      expect(requests).toBe(3);
      await expect(mavenArtifact(coordinate, "0".repeat(64), repositories)).rejects.toThrow("not the 0000");
      await expect(mavenArtifact("com.example:absent:1@aar", "1".repeat(64), repositories)).rejects.toThrow("HTTP 404");
    } finally {
      for (const [key, value] of [["TARVE_CACHE_DIR", environment.cache], ["TARVE_MAVEN_REPOSITORIES", environment.mirrors]] as const) {
        if (value === undefined) delete process.env[key];
        else process.env[key] = value;
      }
      server.stop(true);
    }
  });

  test("plugins' declarations as they ship: push's Java, components and libraries, audio-capture's and camera's permissions and features", () => {
    const entry = app("shipped", {
      push: {
        java: ["./android/java"],
        application: [
          '<provider android:name="dev.tarve.push.TarvePushInit" android:authorities="${applicationId}.tarvepush" android:exported="false"/>',
          '<service android:name="dev.tarve.push.TarvePushService" android:exported="false"><intent-filter android:priority="500"><action android:name="com.google.firebase.MESSAGING_EVENT"/></intent-filter></service>',
          '<meta-data android:name="firebase_messaging_notification_delegation_enabled" android:value="false"/>',
        ],
        libraries: [
          { maven: "androidx.activity:activity:1.0.0@aar", sha256: "d1bc9842455c2e534415d88c44df4d52413b478db9093a1ba36324f705f44c3d" },
          { maven: "androidx.annotation:annotation:1.5.0@jar", sha256: "261fb7c0210858500bab66d34354972a75166ab4182add283780b05513d6ec4a" },
          { maven: "com.google.firebase:firebase-messaging:24.1.2@aar", sha256: "8d587f7f3724d5c3c912a95eecf72b01725462317cd3156dd222301956947661" },
        ],
      },
      "audio-capture": { permissions: ["RECORD_AUDIO"] },
      camera: { permissions: ["CAMERA"], manifest: ['<uses-feature android:name="android.hardware.camera.any" android:required="false"/>'] },
      local: { libraries: [{ path: "./libs/vendor.aar" }] },
    });
    const merged = androidPluginManifest(entry);
    expect(merged.permissions).toEqual(["RECORD_AUDIO", "CAMERA"]);
    expect(merged.manifest).toEqual(['<uses-feature android:name="android.hardware.camera.any" android:required="false"/>']);
    expect(merged.application).toHaveLength(3);
    expect(merged.java).toEqual([join(directory, "shipped", "node_modules", "push", "android", "java")]);
    expect(merged.libraries.map(library => "maven" in library ? library.maven : library.path)).toEqual([
      "androidx.activity:activity:1.0.0@aar", "androidx.annotation:annotation:1.5.0@jar", "com.google.firebase:firebase-messaging:24.1.2@aar",
      join(directory, "shipped", "node_modules", "local", "libs", "vendor.aar"),
    ]);
    const outside = app("outside", { local: { libraries: [{ path: "../push/libs/x.aar" }] } });
    expect(() => androidPluginManifest(outside)).toThrow("must be an .aar or a .jar inside the plugin");
    const notLibrary = app("not-library", { local: { libraries: [{ path: "./x.so" }] } });
    expect(() => androidPluginManifest(notLibrary)).toThrow("must be an .aar or a .jar inside the plugin");
  });
});
