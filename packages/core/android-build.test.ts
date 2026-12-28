import { describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DEFAULT_ANDROID_PERMISSIONS, abisOf, androidAppLink, androidConfig, androidManifest, androidPackageName, androidPermissionName, androidVersionCode, appBundleModule, crc32, goAppEntries, goSource, readZip, usesHaptics, writeAndroidResources, writeZip, zipEntry } from "./android-build";
import { androidPluginManifest, compareMavenVersions } from "./plugins-build";

describe("Android APK metadata", () => {
  test("package names come from the app id, else the name", () => {
    expect(androidPackageName("Acme.Notes", "Notes")).toBe("acme.notes");
    expect(androidPackageName(undefined, "My Counter")).toBe("dev.tarve.my_counter");
    expect(androidPackageName("Single", "x")).toBe("dev.tarve.single");
    expect(androidPackageName("com.1st-party.App", "x")).toBe("com.app_1st_party.app");
  });

  test("version codes order like the semantic version", () => {
    expect(androidVersionCode(undefined)).toBe(1);
    expect(androidVersionCode("1.2.3")).toBe(10203);
    expect(androidVersionCode("2.0.0-beta.1")).toBeGreaterThan(androidVersionCode("1.99.99"));
  });

  test("targets pick their ABIs", () => {
    expect(abisOf("android")).toEqual(["arm64-v8a", "x86_64"]);
    expect(abisOf("android-arm64")).toEqual(["arm64-v8a"]);
    expect(abisOf("android-x64")).toEqual(["x86_64"]);
  });

  test("the manifest runs the runtime in TarveActivity (a NativeActivity)", () => {
    const manifest = androidManifest({ packageName: "dev.tarve.app", label: "A & B", versionCode: 3, versionName: "0.0.3", icon: false });
    expect(manifest).toContain('android:name="dev.tarve.TarveActivity"');
    expect(manifest).toContain('android:launchMode="singleTask"');
    // API 35 is edge-to-edge: TarveActivity reports the window insets the UI is laid out in.
    expect(manifest).toContain('android:targetSdkVersion="35"');
    // share() hands files out through the app's own provider, not exported.
    expect(manifest).toContain('<provider android:name="dev.tarve.TarveFileProvider" android:authorities="dev.tarve.app.tarve.files" android:exported="false" android:grantUriPermissions="true"/>');
    expect(manifest).toContain('<uses-permission android:name="android.permission.USE_BIOMETRIC"/>');
    expect(manifest).not.toContain("ACCESS_FINE_LOCATION");
    expect(manifest).toContain('android:value="tarve_native"');
    expect(manifest).toContain('android:label="A &#38; B"');
    expect(manifest).not.toContain("@mipmap/ic_launcher");
    expect(manifest).toContain('android:name="dev.tarve.TarveMediaService"');
    expect(manifest).toContain('android:foregroundServiceType="mediaPlayback"');
    expect(manifest).toContain('android:name="dev.tarve.TarvePermissions"');
    expect(manifest).toContain('android:name="dev.tarve.TarveNotificationOpen"');
    // Timed and place notifications: re-armed after a reboot or an update.
    expect(manifest).toMatch(/<receiver android:name="dev.tarve.TarveScheduledNotifications" android:exported="false">[\s\S]*BOOT_COMPLETED[\s\S]*MY_PACKAGE_REPLACED[\s\S]*<\/receiver>/);
    expect(manifest).toContain('android:extractNativeLibs="false"');
  });

  test("apps add manifest permissions on top of the defaults", () => {
    expect(androidPermissionName("CAMERA")).toBe("android.permission.CAMERA");
    expect(androidPermissionName("com.example.READ")).toBe("com.example.READ");
    expect(() => androidPermissionName("bad name")).toThrow(TypeError);
    const manifest = androidManifest({ packageName: "dev.tarve.app", label: "A", versionCode: 1, versionName: "1", icon: false, permissions: ["CAMERA", "INTERNET", "android.permission.RECORD_AUDIO"] });
    const declared = [...manifest.matchAll(/<uses-permission android:name="([^"]+)"/g)].map(match => match[1]);
    expect(declared).toEqual([...DEFAULT_ANDROID_PERMISSIONS, "android.permission.CAMERA", "android.permission.RECORD_AUDIO"]);
  });

  test("package.json tarve.android.permissions, per app too", () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-android-config-"));
    try {
      writeFileSync(join(directory, "package.json"), JSON.stringify({ tarve: { android: { permissions: ["CAMERA"] }, apps: { "b.tsx": { android: { permissions: ["RECORD_AUDIO"] } } } } }));
      expect(androidConfig(join(directory, "a.tsx")).permissions).toEqual(["CAMERA"]);
      expect(androidConfig(join(directory, "b.tsx")).permissions).toEqual(["CAMERA", "RECORD_AUDIO"]);
      writeFileSync(join(directory, "package.json"), JSON.stringify({ tarve: { android: { permissions: "CAMERA" } } }));
      expect(() => androidConfig(join(directory, "a.tsx"))).toThrow("package.json tarve.android.permissions must be an array of strings");
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("plugins add permissions and manifest entries, merged once into the app's manifest", () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-android-plugins-"));
    const plugin = (name: string, android: object) => {
      mkdirSync(join(directory, "node_modules", name), { recursive: true });
      writeFileSync(join(directory, "node_modules", name, "package.json"), JSON.stringify({ name, version: "1.0.0", tarve: { plugin: "./index.js", android } }));
    };
    try {
      writeFileSync(join(directory, "package.json"), JSON.stringify({ name: "app", dependencies: { "scanner": "1", "nfc": "1" }, tarve: { android: { permissions: ["CAMERA"] } } }));
      plugin("scanner", {
        permissions: ["CAMERA", "VIBRATE"],
        manifest: ['<uses-feature android:name="android.hardware.camera" android:required="false"/>'],
        application: ['<meta-data android:name="com.scanner.KEY" android:value="abc"/>'],
      });
      plugin("nfc", {
        permissions: ["NFC"],
        manifest: ['<uses-feature android:name="android.hardware.camera" android:required="false"/>', '<uses-feature android:name="android.hardware.nfc"/>'],
      });
      const app = join(directory, "app.tsx");
      const merged = androidPluginManifest(app);
      expect(merged).toEqual({
        permissions: ["CAMERA", "VIBRATE", "NFC"],
        manifest: ['<uses-feature android:name="android.hardware.camera" android:required="false"/>', '<uses-feature android:name="android.hardware.nfc"/>'],
        application: ['<meta-data android:name="com.scanner.KEY" android:value="abc"/>'],
        java: [],
        libraries: [],
      });
      const manifest = androidManifest({
        packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false,
        permissions: [...androidConfig(app).permissions, ...merged.permissions], manifestEntries: merged.manifest, applicationEntries: merged.application,
      });
      const declared = [...manifest.matchAll(/<uses-permission android:name="([^"]+)"/g)].map(match => match[1]);
      expect(declared).toEqual([...DEFAULT_ANDROID_PERMISSIONS, "android.permission.CAMERA", "android.permission.VIBRATE", "android.permission.NFC"]);
      const application = manifest.slice(manifest.indexOf("<application"), manifest.indexOf("</application>"));
      const outside = manifest.slice(0, manifest.indexOf("<application")) + manifest.slice(manifest.indexOf("</application>"));
      expect(outside.match(/<uses-feature android:name="android.hardware.camera"/g)).toHaveLength(1);
      expect(outside).toContain('<uses-feature android:name="android.hardware.nfc"/>');
      expect(application).toContain('<meta-data android:name="com.scanner.KEY" android:value="abc"/>');
      expect(application).not.toContain("uses-feature");

      plugin("nfc", { manifest: ["uses-feature android:name=x"] });
      expect(() => androidPluginManifest(app)).toThrow("one well-formed XML element");
      // Entries that would comment out, close or add to the elements around them once merged.
      for (const entry of [
        '<uses-feature/><!--<x/>',
        '<y/>--><application android:debuggable="true"></application>',
        '<uses-feature android:name="a"/><uses-feature android:name="b"/>',
        '<meta-data android:name="a"/></application><application android:debuggable="true">',
        '<meta-data android:value="<x/>"/>',
        '<service android:name="s"><![CDATA[</service>]]></service>',
        '<?xml-stylesheet href="x"?>',
        '<!DOCTYPE x>',
        '<service android:name="s"><intent-filter></service>',
        '<uses-feature android:name="a" android:name="b"/>',
        '<uses-feature android:name="&xxe;"/>',
        '<uses-feature android:name="a"/> trailing',
      ]) {
        plugin("nfc", { manifest: [entry] });
        expect(() => androidPluginManifest(app)).toThrow("one well-formed XML element");
      }
      plugin("nfc", { application: ['<service android:name="s" android:exported="false">\n  <intent-filter><action android:name="a.b&amp;c"/></intent-filter>\n  text &#x41;\n</service>'] });
      expect(androidPluginManifest(app).application).toContain('<service android:name="s" android:exported="false">\n  <intent-filter><action android:name="a.b&amp;c"/></intent-filter>\n  text &#x41;\n</service>');
      plugin("nfc", { permissions: "NFC" });
      expect(() => androidPluginManifest(app)).toThrow("array of strings");
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("plugins add Java sources and pinned Maven libraries; the highest version of a module wins", () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-android-plugin-java-"));
    const digest = (n: number) => n.toString(16).padStart(64, "0");
    const plugin = (name: string, android: object) => {
      mkdirSync(join(directory, "node_modules", name), { recursive: true });
      writeFileSync(join(directory, "node_modules", name, "package.json"), JSON.stringify({ name, version: "1.0.0", tarve: { plugin: "./index.js", android } }));
    };
    try {
      writeFileSync(join(directory, "package.json"), JSON.stringify({ name: "app", dependencies: { billing: "1", ads: "1" } }));
      plugin("billing", {
        java: ["./android/java"],
        libraries: [{ maven: "com.android.billingclient:billing:8.3.0@aar", sha256: digest(1) }, { maven: "androidx.core:core:1.2.0@aar", sha256: digest(2) }],
        application: ['<provider android:name="b.P" android:authorities="${applicationId}.billing" android:exported="false"/>'],
      });
      plugin("ads", { libraries: [{ maven: "androidx.core:core:1.10.0@aar", sha256: digest(3) }, { maven: "javax.inject:javax.inject:1@jar", sha256: digest(4) }] });
      const app = join(directory, "app.tsx");
      const merged = androidPluginManifest(app);
      expect(merged.java).toEqual([join(directory, "node_modules", "billing", "android", "java")]);
      expect(merged.libraries).toEqual([
        { maven: "com.android.billingclient:billing:8.3.0@aar", sha256: digest(1) },
        { maven: "androidx.core:core:1.10.0@aar", sha256: digest(3) },
        { maven: "javax.inject:javax.inject:1@jar", sha256: digest(4) },
      ]);
      // Entries name the app's package as ${applicationId}, as Android Gradle manifests do.
      const manifest = androidManifest({ packageName: "com.example.shop", label: "Shop", versionCode: 1, versionName: "1", icon: false, applicationEntries: merged.application });
      expect(manifest).toContain('<provider android:name="b.P" android:authorities="com.example.shop.billing" android:exported="false"/>');

      plugin("ads", { libraries: [{ maven: "com.android.billingclient:billing:8.3.0@aar", sha256: digest(9) }] });
      expect(() => androidPluginManifest(app)).toThrow("pin com.android.billingclient:billing:8.3.0@aar to different sha256 digests");
      plugin("ads", { libraries: [{ maven: "javax.inject:javax.inject:1", sha256: digest(4).toUpperCase() }] });
      expect(androidPluginManifest(app).libraries.at(-1)).toEqual({ maven: "javax.inject:javax.inject:1@jar", sha256: digest(4) });
      for (const libraries of [[{ maven: "androidx.core:core:1.0@aar", sha256: "abc" }], [{ maven: "x:..:..@jar", sha256: digest(1) }], [{ maven: "x:.:1@aar", sha256: digest(1) }], [{ maven: "a..b:c:1", sha256: digest(1) }]]) {
        plugin("ads", { libraries });
        expect(() => androidPluginManifest(app)).toThrow("each tarve.android.libraries entry is");
      }
      plugin("ads", { libraries: "androidx.core:core:1.0@aar" });
      expect(() => androidPluginManifest(app)).toThrow("tarve.android.libraries must be an array");
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("Maven versions order numerically, a release above its pre-releases", () => {
    const sorted = ["1.10.0", "1.2.0", "1.2.0-alpha01", "1.2", "2.0.0-rc1", "1.9.22"].sort(compareMavenVersions);
    expect(sorted).toEqual(["1.2", "1.2.0-alpha01", "1.2.0", "1.9.22", "1.10.0", "2.0.0-rc1"]);
  });

  test("file types open documents through VIEW intent-filters", () => {
    const manifest = androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, protocols: ["myapp"], fileTypes: [{ ext: "md", name: "Markdown", mime: "text/markdown" }, { ext: ".TarveNote", name: "Note" }] });
    const activity = manifest.slice(manifest.indexOf('android:name="dev.tarve.TarveActivity"'), manifest.indexOf("</activity>"));
    expect(activity).toContain('<data android:scheme="myapp"/>');
    expect(activity).toContain('<data android:mimeType="text/markdown"/>');
    expect(activity).toContain('<data android:pathPattern=".*\\\\.tarvenote"/>');
    expect(activity.match(/<data android:scheme="content"\/>/g)).toHaveLength(2);
  });

  test("a Go app's dev APK carries the marker that makes it load a pushed library", () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-android-go-"));
    try {
      const library = join(directory, "libtarveapp.so");
      writeFileSync(library, "go app");
      const dev = goAppEntries({ "arm64-v8a": library }, true);
      expect(dev.map(entry => entry.name)).toEqual(["lib/arm64-v8a/libtarveapp.so", "assets/tarve/dev"]);
      expect(new TextDecoder().decode(readZip(writeZip(dev, () => 4))[0]!.data)).toBe("go app");
      expect(goAppEntries({ "arm64-v8a": library }, false).map(entry => entry.name)).toEqual(["lib/arm64-v8a/libtarveapp.so"]);
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("App Links are verified VIEW filters per host, share targets SEND filters, and only a dev APK is debuggable", () => {
    const links = ["https://example.com/items", "https://example.com/users", "https://*.example.org", "http://old.example.net/"].map(link => androidAppLink(link));
    expect(links).toEqual([
      { scheme: "https", host: "example.com", pathPrefix: "/items" }, { scheme: "https", host: "example.com", pathPrefix: "/users" },
      { scheme: "https", host: "*.example.org" }, { scheme: "http", host: "old.example.net" },
    ]);
    for (const bad of ["example.com", "myapp://x", "https://example.com?x=1", "https://localhost/"]) expect(() => androidAppLink(bad)).toThrow(TypeError);
    const manifest = androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, appLinks: links, shareTargets: ["text/plain", "image/*"] });
    const filters = [...manifest.matchAll(/<intent-filter[^>]*>[\s\S]*?<\/intent-filter>/g)].map(match => match[0]);
    const verified = filters.filter(filter => filter.includes('android:autoVerify="true"'));
    expect(verified).toHaveLength(3);
    expect(verified[0]).toContain('<data android:host="example.com"/>');
    expect(verified[0]!.match(/android:pathPrefix="([^"]+)"/g)).toEqual(['android:pathPrefix="/items"', 'android:pathPrefix="/users"']);
    expect(verified[1]).toContain('<data android:host="*.example.org"/>');
    expect(verified[1]).not.toContain("pathPrefix");
    for (const filter of verified) expect(filter).toContain('<category android:name="android.intent.category.BROWSABLE"/>');
    const sends = filters.filter(filter => filter.includes("android.intent.action.SEND"));
    expect(sends.map(filter => /action android:name="([^"]+)"/.exec(filter)![1])).toEqual(["android.intent.action.SEND", "android.intent.action.SEND_MULTIPLE"]);
    for (const filter of sends) expect(filter).toContain('<data android:mimeType="image/*"/>');
    expect(manifest).not.toContain("android:debuggable");
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, debuggable: true })).toContain('android:debuggable="true"');
  });

  test("only an app that vibrates declares VIBRATE", () => {
    const vibrate = '<uses-permission android:name="android.permission.VIBRATE"/>';
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false })).not.toContain(vibrate);
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, haptics: true })).toContain(vibrate);
    expect(usesHaptics('import { vibrate } from "@tarve/core";\nvibrate([80, 60]);', "js")).toBe(true);
    expect(usesHaptics('await app.hapticFeedback("confirm");', "js")).toBe(true);
    expect(usesHaptics('app.share({ text: "hi" }); const vibrated = false;', "js")).toBe(false);
    expect(usesHaptics('import { vibrate as buzz } from "@tarve/core";\nbuzz([80]);', "js")).toBe(true);
    expect(usesHaptics("const { hapticFeedback: tap } = app;\ntap(\"confirm\");", "js")).toBe(true);
    expect(usesHaptics("a.Vibrate(200, 100)", "go")).toBe(true);
    expect(usesHaptics("a.HapticFeedback(\"confirm\")", "go")).toBe(true);
    expect(usesHaptics("buzz := a.Vibrate\nbuzz(80)", "go")).toBe(true);
    expect(usesHaptics("a.Share(tarve.ShareOptions{})", "go")).toBe(false);
    expect(usesHaptics("tarve::vibrate(&[80, 60]);", "rust")).toBe(true);
    expect(usesHaptics("use tarve::haptic_feedback as tap;", "rust")).toBe(true);
    expect(usesHaptics("tarve::share(ShareOptions::default());", "rust")).toBe(false);
  });

  // The real go command, which with an empty build cache first indexes the standard packages
  // runtime builds with: seconds on a fresh CI runner.
  test("a Go app's haptics count from any package of its module the app builds with", () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-android-go-haptics-"));
    try {
      writeFileSync(join(directory, "go.mod"), "module example.com/buzzer\n\ngo 1.25.0\n");
      writeFileSync(join(directory, "main.go"), 'package main\n\nimport "example.com/buzzer/feel"\n\nfunc main() { feel.Tap() }\n');
      mkdirSync(join(directory, "feel"));
      writeFileSync(join(directory, "feel", "feel.go"), "package feel\n\ntype device struct{}\n\nfunc (device) Vibrate(pattern ...float64) {}\n\n// Tap vibrates once.\nfunc Tap() { device{}.Vibrate(80) }\n");
      mkdirSync(join(directory, "unused"));
      writeFileSync(join(directory, "unused", "unused.go"), "package unused\n\nfunc HapticFeedback() {}\n");
      const source = goSource(directory);
      expect(source).toContain("device{}.Vibrate(80)");
      expect(source).not.toContain("func HapticFeedback()");
      expect(usesHaptics(source, "go")).toBe(true);
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  }, 60_000);

  test("package.json adaptive icon, splash, App Links and share targets become resources and filters", () => {
    const directory = mkdtempSync(join(tmpdir(), "tarve-android-resources-"));
    try {
      for (const name of ["fg.png", "mono.png", "bg.png", "splash.png"]) writeFileSync(join(directory, name), new Uint8Array([0x89, 0x50, 0x4e, 0x47, name.length]));
      writeFileSync(join(directory, "package.json"), JSON.stringify({ tarve: { android: {
        appLinks: ["https://example.com/items"], shareTargets: ["text/plain", "image/*", "text/plain"],
        adaptiveIcon: { foreground: "fg.png", background: "#1E293B", monochrome: "mono.png" },
        splash: { background: "#0f172a", icon: "splash.png" },
      } } }));
      const config = androidConfig(join(directory, "app.tsx"));
      expect(config).toEqual({
        permissions: [], appLinks: [{ scheme: "https", host: "example.com", pathPrefix: "/items" }], shareTargets: ["text/plain", "image/*"],
        adaptiveIcon: { foreground: join(directory, "fg.png"), background: "#1e293b", monochrome: join(directory, "mono.png") },
        splash: { background: "#0f172a", icon: join(directory, "splash.png") },
      });
      const resources = join(directory, "res");
      writeAndroidResources(resources, config, new Uint8Array([1]));
      const read = (path: string) => readFileSync(join(resources, path), "utf8");
      expect(read("mipmap-anydpi-v26/ic_launcher.xml")).toContain('<background android:drawable="@color/tarve_icon_background"/>');
      expect(read("mipmap-anydpi-v26/ic_launcher.xml")).toContain('<monochrome android:drawable="@drawable/tarve_icon_monochrome"/>');
      expect([...readFileSync(join(resources, "drawable-nodpi/tarve_icon_foreground.png"))]).toEqual([0x89, 0x50, 0x4e, 0x47, 6]);
      expect(existsSync(join(resources, "mipmap/ic_launcher.png"))).toBe(true);
      expect(read("values/colors.xml")).toContain('<color name="tarve_icon_background">#FF1E293B</color>');
      expect(read("values/colors.xml")).toContain('<color name="tarve_splash_background">#FF0F172A</color>');
      expect(read("values/styles.xml")).toContain('<item name="android:windowBackground">@color/tarve_splash_background</item>');
      expect(read("values-v31/styles.xml")).toContain('<item name="android:windowSplashScreenAnimatedIcon">@drawable/tarve_splash_icon</item>');
      expect(read("values-v31/styles.xml")).toContain('<item name="android:windowSplashScreenBackground">@color/tarve_splash_background</item>');
      // An image background, and no splash: the theme stays black and v31 keeps the system's own.
      const plain = join(directory, "plain");
      writeAndroidResources(plain, { adaptiveIcon: { foreground: join(directory, "fg.png"), background: join(directory, "bg.png") } }, undefined);
      expect(readFileSync(join(plain, "mipmap-anydpi-v26/ic_launcher.xml"), "utf8")).toContain('<background android:drawable="@drawable/tarve_icon_background"/>');
      expect(existsSync(join(plain, "values-v31"))).toBe(false);
      expect(existsSync(join(plain, "values/colors.xml"))).toBe(false);
      expect(readFileSync(join(plain, "values/styles.xml"), "utf8")).toContain("@android:color/black");

      const malformed: [Record<string, unknown>, string][] = [
        [{ splash: { background: "navy" } }, "tarve.android.splash.background must be a #rrggbb colour"],
        [{ adaptiveIcon: { foreground: "missing.png", background: "#000000" } }, "tarve.android.adaptiveIcon.foreground: "],
        [{ adaptiveIcon: { foreground: "fg.png", background: "#000000", monochrome: "mono.jpg" } }, "tarve.android.adaptiveIcon.monochrome must be a .png path"],
        [{ shareTargets: ["text"] }, "tarve.android.shareTargets must be MIME types"],
        [{ appLinks: ["ftp://x.y"] }, "tarve.android.appLinks: \"ftp://x.y\" is not an https://host[/path] App Link"],
        [{ cleartextTraffic: "yes" }, "tarve.android.cleartextTraffic must be a boolean"],
        [{ notificationIcon: "bell.svg" }, "tarve.android.notificationIcon must be a .png path"],
      ];
      for (const [android, message] of malformed) {
        writeFileSync(join(directory, "package.json"), JSON.stringify({ tarve: { android } }));
        expect(() => androidConfig(join(directory, "app.tsx"))).toThrow(`package.json ${message}`);
      }
    } finally {
      rmSync(directory, { recursive: true, force: true });
    }
  });

  test("an App Bundle module moves the manifest and dex", () => {
    const bytes = new Uint8Array([1]);
    const module = appBundleModule([zipEntry("AndroidManifest.xml", bytes, true), zipEntry("resources.pb", bytes, true), zipEntry("res/mipmap/ic_launcher.png", bytes, false)], [zipEntry("classes.dex", bytes, true), zipEntry("lib/x86_64/libtarve_native.so", bytes, false), zipEntry("assets/tarve/app.js", bytes, true)]);
    expect(module.map(entry => entry.name)).toEqual(["manifest/AndroidManifest.xml", "resources.pb", "res/mipmap/ic_launcher.png", "dex/classes.dex", "lib/x86_64/libtarve_native.so", "assets/tarve/app.js"]);
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, bundle: true })).not.toContain("extractNativeLibs");
    // A Bun app's executable must be extracted to run.
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, extractNativeLibs: true })).toContain('android:extractNativeLibs="true"');
    // Plain http:// (a LAN media server) only when the app asks for it in package.json.
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false })).not.toContain("usesCleartextTraffic");
    expect(androidManifest({ packageName: "a.b", label: "A", versionCode: 1, versionName: "1", icon: false, cleartextTraffic: true })).toContain('android:usesCleartextTraffic="true"');
  });
});

describe("APK ZIP writer", () => {
  test("crc32 matches the ZIP polynomial", () => {
    expect(crc32(new TextEncoder().encode("123456789"))).toBe(0xcbf43926);
  });

  test("entries round-trip and stored libraries start at page boundaries", () => {
    const text = new TextEncoder().encode("hello ".repeat(100));
    const library = new Uint8Array(5000).map((_, index) => index & 0xff);
    const zip = writeZip([zipEntry("assets/a.txt", text, true), zipEntry("lib/x86_64/libx.so", library, false), zipEntry("odd", new Uint8Array([1]), false)], name => name.endsWith(".so") ? 16384 : 4);
    const entries = readZip(zip);
    expect(entries.map(entry => [entry.name, entry.method])).toEqual([["assets/a.txt", 8], ["lib/x86_64/libx.so", 0], ["odd", 0]]);
    const so = entries[1]!;
    expect(so.data.byteOffset % 16384).toBe(0);
    expect([...so.data]).toEqual([...library]);
    expect(entries[2]!.data.byteOffset % 4).toBe(0);
    expect(entries[0]!.size).toBe(text.length);
  });
});
