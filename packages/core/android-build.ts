/**
 * `tarve build --target android`: an APK with the Tarve runtime (<abi>/libtarve_native.so from
 * @tarve/android-runtime or a checkout's native/android, a NativeActivity) and the app beside it,
 * from either side:
 *
 * - a TSX/JS app (written for Bun or Node.js), bundled for the QuickJS-ng engine the runtime
 *   embeds on Android (android/prelude.ts, native/src/android/qjs.rs): assets/tarve/app.js;
 * - a Go app (a main package directory), built with the NDK as libtarveapp.so, whose
 *   `main` the runtime calls (native/src/android.rs).
 *
 * Needs the Android SDK (build-tools, a platform) and a JDK for signing; Go apps also the NDK.
 */
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { delimiter, dirname, join, relative, resolve } from "node:path";
import { metadataOverrides, type BuildOptions } from "./build";
import { androidLibraryParts, mergeManifestEntries, withoutGrantedPermissions } from "./android-libraries";
import { appManifest } from "./app-manifest";
import { ANDROID_RUNTIME_PACKAGE, androidRuntimeDirectory } from "./android-runtime";
import { buildMetadata } from "./package-metadata";
import { cacheRoot } from "./node-target";
import { bundleAndroidJs, type AndroidBundle } from "./android-bundle";
import { androidPluginManifest, androidPluginNatives, pluginNativeRuntimeLines, type PluginNativeEmbed } from "./plugins-build";
import { androidFileIntentFilters, androidIntentFilters, type FileTypeAssociation } from "./src/associations";
import { resolveAppAssociations } from "./associations-config";
import { appSource } from "./native-features";
import { type ZipEntry, readZip, zipEntry, writeZip } from "./android-zip";
export { crc32, readZip, writeZip, zipEntry, type ZipEntry } from "./android-zip";
import { MIN_SDK, exe, androidSdk, buildTools, platformJar, jdk, androidPackageName, androidVersionCode, escapeXml, ndkTools } from "./android-sdk";
export { androidNdk, androidPackageName, androidSdk, androidVersionCode } from "./android-sdk";

export const ANDROID_ABIS = ["arm64-v8a", "x86_64"] as const;
export type AndroidAbi = typeof ANDROID_ABIS[number];
export const ANDROID_TARGETS = ["android", "android-arm64", "android-x64"] as const;
export type AndroidTarget = typeof ANDROID_TARGETS[number];

export interface AndroidBuildOptions extends Omit<BuildOptions, "target" | "runtime" | "nativeLibrary"> {
  /** "android" packs every ABI with a native library; the others one each. */
  target?: AndroidTarget;
  /** Directory with <abi>/libtarve_native.so. Defaults to androidRuntimeDirectory(): TARVE_ANDROID_NATIVE, a checkout's native/android, then @tarve/android-runtime. */
  nativeDirectory?: string;
  /** Signing keystore. Defaults to TARVE_ANDROID_KEYSTORE, then the debug keystore (~/.android/debug.keystore, created when missing). */
  keystore?: string;
  /** "apk" (installable, the default) or "aab" (an Android App Bundle for Google Play); an outfile ending in .aab picks "aab". */
  format?: AndroidFormat;
  /** Extra manifest permissions (`CAMERA` or `android.permission.CAMERA`), added to package.json `tarve.android.permissions`. */
  permissions?: string[];
  /**
   * The JS engine on the device: "quickjs" (default; QuickJS-ng inside the runtime, a few MB) or
   * "bun" (the app as a Bun executable started by the activity: Bun's full API, ~45 MB more per
   * ABI in the download). Go apps ignore it.
   */
  runtime?: AndroidRuntime;
  /** bundletool jar for "aab". Defaults to TARVE_BUNDLETOOL, then a pinned release downloaded once into the Tarve cache. */
  bundletool?: string;
  /** Deep-link schemes (`myapp` for `myapp://…`) the activity opens, beside package.json `tarve.protocols`. */
  protocols?: string[];
  /** `tarve dev`: the APK runs the bundle (a Go app: the libtarveapp.so) pushed to <external files>/dev/ when there is one (assets/tarve/dev marks it). */
  dev?: boolean;
  /** The JS bundle, already built (`tarve dev` bundles first); bundled here when absent. */
  bundled?: AndroidBundle;
  /** A Go app's libtarveapp.so by ABI, already built (`tarve dev` builds the device's first); built here for the other ABIs. */
  goLibraries?: Partial<Record<AndroidAbi, string>>;
  /** Plugin libraries to pack, as `bundled` registered them (androidPluginNatives); planned here when absent. */
  pluginNatives?: { abi: string; embed: PluginNativeEmbed }[];
  /**
   * A Rust app (rust-android.ts): its binary linked with the runtime by ABI, packed as
   * lib/<abi>/libtarve_native.so in place of the runtime's own, and its crate's sources (what
   * `usesHaptics` reads). No JavaScript, plugins or Go.
   */
  rust?: { libraries: Partial<Record<AndroidAbi, string>>; source: string };
}

export type AndroidFormat = "apk" | "aab";
export type AndroidRuntime = "quickjs" | "bun";

/**
 * What every Tarve APK declares: network, background playback, notifications (app.notify, the
 * media notification) and `authenticate()` (USE_BIOMETRIC, granted at install, no prompt).
 * Location is not here: an app that calls getCurrentPosition adds ACCESS_FINE_LOCATION /
 * ACCESS_COARSE_LOCATION (package.json `tarve.android.permissions`). VIBRATE comes with haptics
 * ({@link usesHaptics}).
 */
export const DEFAULT_ANDROID_PERMISSIONS = [
  "android.permission.INTERNET",
  "android.permission.FOREGROUND_SERVICE",
  "android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK",
  "android.permission.POST_NOTIFICATIONS",
  "android.permission.WAKE_LOCK",
  "android.permission.USE_BIOMETRIC",
] as const;

/**
 * Whether the app's own code (a Go app's module, {@link goSource}; a Rust app's crate; else the JS
 * app's with @tarve/core left out) names its API's `vibrate`/`hapticFeedback` (Go:
 * `Vibrate`/`HapticFeedback`, Rust: `vibrate`/`haptic_feedback`), called, imported under another
 * name or passed along: its APK then declares VIBRATE (granted at install, no prompt). An app that
 * vibrates only through a plugin or another module lists it in its `tarve.android.permissions`.
 */
export function usesHaptics(source: string, language: "js" | "go" | "rust"): boolean {
  return (language === "go" ? /\b(?:Vibrate|HapticFeedback)\b/ : language === "rust" ? /\b(?:vibrate|haptic_feedback)\b/ : /\b(?:vibrate|hapticFeedback)\b/).test(source);
}

/**
 * A Go app's own sources: the .go files, as an Android build takes them, of every package of
 * its module that its main package builds with.
 */
export function goSource(entrypoint: string): string {
  const path = resolve(entrypoint);
  const directory = path.endsWith(".go") ? dirname(path) : path;
  // A line a package: its directory and files, tab-separated; empty for one of another module.
  const listing = execFileSync("go", ["list", "-deps", "-f", "{{if .Module}}{{if .Module.Main}}{{.Dir}}{{range .GoFiles}}\t{{.}}{{end}}{{range .CgoFiles}}\t{{.}}{{end}}{{end}}{{end}}", "."], {
    cwd: directory,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
    env: { ...process.env, GOOS: "android", GOARCH: "arm64", CGO_ENABLED: "1" },
  });
  return listing.split("\n").flatMap(line => {
    const [packageDirectory, ...files] = line.trim() ? line.trimEnd().split("\t") : [];
    return files.map(file => readFileSync(join(packageDirectory!, file), "utf8"));
  }).join("\n");
}

/** `CAMERA` → `android.permission.CAMERA`; a name with a dot (`com.example.READ`) is kept. */
export function androidPermissionName(name: string): string {
  const trimmed = name.trim();
  if (!/^[A-Za-z_][A-Za-z0-9_.]*$/.test(trimmed)) throw new TypeError(`Invalid Android permission: ${JSON.stringify(name)}`);
  return trimmed.includes(".") ? trimmed : `android.permission.${trimmed}`;
}

/** An adaptive launcher icon (Android 8+): `foreground` and `monochrome` (Android 13 themed icons) are .png layers (108 dp, the middle 66 dp always shown); `background` a .png or a `#rrggbb` colour. */
export interface AndroidAdaptiveIcon { foreground: string; background: string; monochrome?: string }
/** The launch splash screen (the SplashScreen API, Android 12+; the background colour alone before): `background` a `#rrggbb` colour, `icon` a .png (288 dp, inside a 192 dp circle). */
export interface AndroidSplash { background: string; icon?: string }
/** An App Link: `https://<host>[/<path prefix>]` the app opens instead of the browser, verified through the host's `/.well-known/assetlinks.json` (`autoVerify`). */
export interface AndroidAppLink { scheme: "https" | "http"; host: string; pathPrefix?: string }

export interface AndroidConfig {
  permissions: string[];
  notificationIcon?: string;
  cleartextTraffic?: boolean;
  appLinks?: AndroidAppLink[];
  adaptiveIcon?: AndroidAdaptiveIcon;
  splash?: AndroidSplash;
  /** MIME types (`text/plain`, `image/*`) the app takes from Android's share sheet (`app.onShareReceived`). */
  shareTargets?: string[];
}

const COLOR = /^#[0-9a-f]{6}$/i;
const MIME = /^[a-z*][\w.+-]*\/[\w.+*-]+$/i;

/** `https://example.com/items` as an App Link; throws on anything else. */
export function androidAppLink(url: string, where = "appLinks", source = "package.json"): AndroidAppLink {
  const match = typeof url === "string" ? /^(https?):\/\/(\*\.)?([a-z0-9-]+(?:\.[a-z0-9-]+)+)(\/[^?#\s]*)?$/i.exec(url.trim()) : null;
  if (!match) throw new TypeError(`${source} ${where}: ${JSON.stringify(url)} is not an https://host[/path] App Link`);
  const path = match[4] && match[4] !== "/" ? match[4] : undefined;
  return { scheme: match[1]!.toLowerCase() as "https" | "http", host: `${match[2] ?? ""}${match[3]!.toLowerCase()}`, ...path ? { pathPrefix: path } : {} };
}

/**
 * package.json `tarve.android` (and `tarve.apps["<entry>"].android` for one entry of a
 * multi-app package; a Rust app's Cargo.toml `[package.metadata.tarve.android]`):
 * `{ "permissions": ["CAMERA", "RECORD_AUDIO"], "notificationIcon": "bell.png",
 * "appLinks": ["https://example.com/items"], "adaptiveIcon": { "foreground": "fg.png", "background": "#1e293b",
 * "monochrome": "mono.png" }, "splash": { "background": "#1e293b", "icon": "splash.png" }, "shareTargets": ["text/plain", "image/*"] }`.
 */
export function androidConfig(entrypoint: string): AndroidConfig {
  const entry = resolve(entrypoint);
  const found = appManifest(entry);
  if (!found) return { permissions: [] };
  const { root: directory, source } = found;
  const tarve = (found.manifest as { tarve?: { android?: unknown; apps?: Record<string, { android?: unknown }> } }).tarve;
  const key = relative(directory, entry).replaceAll("\\", "/");
  const permissions: string[] = [];
  let notificationIcon: string | undefined;
  let cleartextTraffic: boolean | undefined;
  let appLinks: AndroidAppLink[] | undefined;
  let adaptiveIcon: AndroidAdaptiveIcon | undefined;
  let splash: AndroidSplash | undefined;
  let shareTargets: string[] | undefined;
  const png = (value: unknown, name: string): string => {
    if (typeof value !== "string" || !value.toLowerCase().endsWith(".png")) throw new TypeError(`${source} ${name} must be a .png path`);
    const file = resolve(directory, value);
    if (!existsSync(file)) throw new Error(`${source} ${name}: ${file} not found`);
    return file;
  };
  const color = (value: unknown, name: string): string => {
    if (typeof value !== "string" || !COLOR.test(value)) throw new TypeError(`${source} ${name} must be a #rrggbb colour`);
    return value.toLowerCase();
  };
  for (const [where, android] of [["tarve.android", tarve?.android], [`tarve.apps["${key}"].android`, (tarve?.apps?.[key] ?? tarve?.apps?.["./" + key])?.android]] as const) {
    if (android === undefined) continue;
    const { permissions: list, notificationIcon: icon, cleartextTraffic: cleartext, appLinks: links, adaptiveIcon: adaptive, splash: splashScreen, shareTargets: targets } = android as Record<string, unknown>;
    if (cleartext !== undefined) {
      if (typeof cleartext !== "boolean") throw new TypeError(`${source} ${where}.cleartextTraffic must be a boolean`);
      cleartextTraffic = cleartext;
    }
    if (list !== undefined && (!Array.isArray(list) || list.some(item => typeof item !== "string"))) throw new TypeError(`${source} ${where}.permissions must be an array of strings`);
    permissions.push(...(list as string[] | undefined) ?? []);
    if (icon !== undefined) {
      if (typeof icon !== "string" || !icon.toLowerCase().endsWith(".png")) throw new TypeError(`${source} ${where}.notificationIcon must be a .png path`);
      notificationIcon = resolve(directory, icon);
      if (!existsSync(notificationIcon)) throw new Error(`Notification icon not found: ${notificationIcon}`);
    }
    if (links !== undefined) {
      if (!Array.isArray(links)) throw new TypeError(`${source} ${where}.appLinks must be an array of https:// URLs`);
      appLinks = links.map(link => androidAppLink(link as string, `${where}.appLinks`, source));
    }
    if (adaptive !== undefined) {
      const { foreground, background, monochrome } = (adaptive ?? {}) as Record<string, unknown>;
      adaptiveIcon = {
        foreground: png(foreground, `${where}.adaptiveIcon.foreground`),
        background: typeof background === "string" && background.startsWith("#") ? color(background, `${where}.adaptiveIcon.background`) : png(background, `${where}.adaptiveIcon.background`),
        ...monochrome !== undefined ? { monochrome: png(monochrome, `${where}.adaptiveIcon.monochrome`) } : {},
      };
    }
    if (splashScreen !== undefined) {
      const { background, icon: splashIcon } = (splashScreen ?? {}) as Record<string, unknown>;
      splash = { background: color(background, `${where}.splash.background`), ...splashIcon !== undefined ? { icon: png(splashIcon, `${where}.splash.icon`) } : {} };
    }
    if (targets !== undefined) {
      if (!Array.isArray(targets) || targets.some(target => typeof target !== "string" || !MIME.test(target))) throw new TypeError(`${source} ${where}.shareTargets must be MIME types such as "text/plain" or "image/*"`);
      shareTargets = [...new Set(targets as string[])];
    }
  }
  return {
    permissions, ...notificationIcon ? { notificationIcon } : {}, ...cleartextTraffic ? { cleartextTraffic } : {},
    ...appLinks?.length ? { appLinks } : {}, ...adaptiveIcon ? { adaptiveIcon } : {}, ...splash ? { splash } : {}, ...shareTargets?.length ? { shareTargets } : {},
  };
}

/** One verified VIEW intent-filter per scheme and host (`autoVerify`: Android checks the host's assetlinks.json at install). */
export function androidAppLinkFilters(links: readonly AndroidAppLink[] = [], indent = "      "): string {
  const hosts = new Map<string, AndroidAppLink[]>();
  for (const link of links) hosts.set(`${link.scheme}://${link.host}`, [...hosts.get(`${link.scheme}://${link.host}`) ?? [], link]);
  return [...hosts.values()].map(group => [
    `${indent}<intent-filter android:autoVerify="true">`,
    `${indent}  <action android:name="android.intent.action.VIEW"/>`,
    `${indent}  <category android:name="android.intent.category.DEFAULT"/>`,
    `${indent}  <category android:name="android.intent.category.BROWSABLE"/>`,
    `${indent}  <data android:scheme="${group[0]!.scheme}"/>`,
    `${indent}  <data android:host="${escapeXml(group[0]!.host)}"/>`,
    // A host without a path opens every path; otherwise each prefix it lists.
    ...group.some(link => !link.pathPrefix) ? [] : group.map(link => `${indent}  <data android:pathPrefix="${escapeXml(link.pathPrefix!)}"/>`),
    `${indent}</intent-filter>`,
  ].join("\n") + "\n").join("");
}

/** SEND and SEND_MULTIPLE intent-filters for the MIME types the app takes from the share sheet. */
export function androidShareFilters(types: readonly string[] = [], indent = "      "): string {
  if (!types.length) return "";
  return ["android.intent.action.SEND", "android.intent.action.SEND_MULTIPLE"].map(action => [
    `${indent}<intent-filter>`,
    `${indent}  <action android:name="${action}"/>`,
    `${indent}  <category android:name="android.intent.category.DEFAULT"/>`,
    ...types.map(type => `${indent}  <data android:mimeType="${escapeXml(type)}"/>`),
    `${indent}</intent-filter>`,
  ].join("\n") + "\n").join("");
}

/** The default notification small icon: a bell (Material Icons, Apache-2.0), white on transparent. */
const NOTIFICATION_ICON = `<?xml version="1.0" encoding="utf-8"?>
<vector xmlns:android="http://schemas.android.com/apk/res/android" android:width="24dp" android:height="24dp" android:viewportWidth="24" android:viewportHeight="24">
  <path android:fillColor="#FFFFFFFF" android:pathData="M12,22c1.1,0 2,-0.9 2,-2h-4c0,1.1 0.89,2 2,2zM18,16v-5c0,-3.07 -1.64,-5.64 -4.5,-6.32L13.5,4c0,-0.83 -0.67,-1.5 -1.5,-1.5s-1.5,0.67 -1.5,1.5v0.68C7.63,5.36 6,7.92 6,11v5l-2,2v1h16v-1l-2,-2z"/>
</vector>
`;

/** 35 draws edge-to-edge: TarveActivity reports the window insets and the runtime lays out inside them. */
const TARGET_SDK = 35;

export function isAndroidTarget(value: string): value is AndroidTarget {
  return (ANDROID_TARGETS as readonly string[]).includes(value);
}

export function abisOf(target: AndroidTarget = "android"): AndroidAbi[] {
  return target === "android-arm64" ? ["arm64-v8a"] : target === "android-x64" ? ["x86_64"] : [...ANDROID_ABIS];
}

/**
 * The APK's AndroidManifest.xml. `manifestEntries` (elements inside `<manifest>`) and
 * `applicationEntries` (inside `<application>`) come from plugins (`androidPluginManifest`).
 */
export function androidManifest(options: {
  packageName: string; label: string; versionCode: number; versionName: string; icon: boolean; permissions?: readonly string[]; cleartextTraffic?: boolean; bundle?: boolean;
  extractNativeLibs?: boolean; protocols?: readonly string[]; fileTypes?: readonly FileTypeAssociation[]; appLinks?: readonly AndroidAppLink[]; shareTargets?: readonly string[];
  manifestEntries?: readonly string[]; applicationEntries?: readonly string[];
  /** `tarve dev`: the APK is debuggable (`run-as`, a debugger, profilers); a release build never is. */
  debuggable?: boolean;
  /** The app vibrates ({@link usesHaptics}): VIBRATE. */
  haptics?: boolean;
}): string {
  // Plugin entries name the app's package the way Android Gradle manifests do.
  const placeholders = (text: string) => text.replaceAll("${applicationId}", options.packageName);
  const permissions = [...new Set([
    ...DEFAULT_ANDROID_PERMISSIONS, ...options.haptics ? ["android.permission.VIBRATE"] : [], ...(options.permissions ?? []).map(name => androidPermissionName(placeholders(name))),
  ])];
  const entries = (list: readonly string[] | undefined, indent: string) => (list ?? []).map(entry => `${indent}${placeholders(entry)}\n`).join("");
  return `<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android"
    package="${options.packageName}"
    android:versionCode="${options.versionCode}"
    android:versionName="${escapeXml(options.versionName)}">
  <uses-sdk android:minSdkVersion="${MIN_SDK}" android:targetSdkVersion="${TARGET_SDK}"/>
  <queries><intent><action android:name="android.speech.RecognitionService"/></intent></queries>
${permissions.map(name => `  <uses-permission android:name="${escapeXml(name)}"/>`).join("\n")}
${entries(options.manifestEntries, "  ")}  <application
      android:label="${escapeXml(options.label)}"${options.icon ? `
      android:icon="@mipmap/ic_launcher"` : ""}
      android:hasCode="true"${options.debuggable ? `
      android:debuggable="true"` : ""}${options.cleartextTraffic ? `
      android:usesCleartextTraffic="true"` : ""}${options.bundle ? "" : `
      android:extractNativeLibs="${options.extractNativeLibs ? "true" : "false"}"`}>
    <activity
        android:name="dev.tarve.TarveActivity"
        android:exported="true"
        android:launchMode="singleTask"
        android:theme="@style/TarveTheme"
        android:windowSoftInputMode="adjustResize"
        android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboard|keyboardHidden|navigation|density|fontScale|uiMode|locale|layoutDirection">
      <meta-data android:name="android.app.lib_name" android:value="tarve_native"/>
      <intent-filter>
        <action android:name="android.intent.action.MAIN"/>
        <category android:name="android.intent.category.LAUNCHER"/>
      </intent-filter>
${androidIntentFilters(options.protocols)}${androidAppLinkFilters(options.appLinks)}${androidFileIntentFilters(options.fileTypes)}${androidShareFilters(options.shareTargets)}    </activity>
    <activity android:name="dev.tarve.TarveWebSignIn" android:exported="false" android:theme="@android:style/Theme.Material.Light.NoActionBar"
        android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboard|keyboardHidden|density|fontScale|uiMode"/>
    <activity android:name="dev.tarve.TarveFilePicker" android:exported="false" android:theme="@android:style/Theme.Translucent.NoTitleBar"
        android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboard|keyboardHidden|density|fontScale|uiMode"/>
    <activity android:name="dev.tarve.TarvePermissions" android:exported="false" android:theme="@android:style/Theme.Translucent.NoTitleBar"
        android:configChanges="orientation|screenSize|smallestScreenSize|screenLayout|keyboard|keyboardHidden|density|fontScale|uiMode"/>
    <activity android:name="dev.tarve.TarveNotificationOpen" android:exported="false" android:excludeFromRecents="true"
        android:theme="@android:style/Theme.Translucent.NoTitleBar"/>
    <receiver android:name="dev.tarve.TarveScheduledNotifications" android:exported="false">
      <intent-filter>
        <action android:name="android.intent.action.BOOT_COMPLETED"/>
        <action android:name="android.intent.action.MY_PACKAGE_REPLACED"/>
      </intent-filter>
    </receiver>
    <service android:name="dev.tarve.TarveMediaService" android:exported="false" android:foregroundServiceType="mediaPlayback"/>
    <service android:name="dev.tarve.TarveKeepAlive" android:exported="false" android:foregroundServiceType="specialUse">
      <property android:name="android.app.PROPERTY_SPECIAL_USE_FGS_SUBTYPE" android:value="Keeps the app's open network sessions running in the background"/>
    </service>
    <provider android:name="dev.tarve.TarveFileProvider" android:authorities="${options.packageName}.tarve.files" android:exported="false" android:grantUriPermissions="true"/>
${entries(options.applicationEntries, "    ")}  </application>
</manifest>
`;
}

/**
 * The activity's theme: no action bar, and black system bars with light icons until the app
 * draws: then the app's background is behind them (TarveActivity makes them transparent from
 * Android 11) and TarveSystemBars picks icons that read on it.
 */
export function androidTheme(splash?: AndroidSplash): string {
  return `<?xml version="1.0" encoding="utf-8"?>
<resources>
  <style name="TarveTheme" parent="@android:style/Theme.Material.NoActionBar">
    <item name="android:windowBackground">${splash ? "@color/tarve_splash_background" : "@android:color/black"}</item>
    <item name="android:statusBarColor">@android:color/black</item>
    <item name="android:navigationBarColor">@android:color/black</item>
    <item name="android:windowLightStatusBar">false</item>
    <item name="android:windowLightNavigationBar">false</item>
  </style>
</resources>
`;
}

/**
 * The theme on Android 12+ (values-v31) with a configured splash: the SplashScreen API's
 * background and icon, shown from the launch until the app's first frame.
 */
export function androidSplashTheme(splash: AndroidSplash): string {
  return `<?xml version="1.0" encoding="utf-8"?>
<resources>
  <style name="TarveTheme" parent="@android:style/Theme.Material.NoActionBar">
    <item name="android:windowBackground">@color/tarve_splash_background</item>
    <item name="android:statusBarColor">@android:color/black</item>
    <item name="android:navigationBarColor">@android:color/black</item>
    <item name="android:windowLightStatusBar">false</item>
    <item name="android:windowLightNavigationBar">false</item>
    <item name="android:windowSplashScreenBackground">@color/tarve_splash_background</item>${splash.icon ? `
    <item name="android:windowSplashScreenAnimatedIcon">@drawable/tarve_splash_icon</item>` : ""}
  </style>
</resources>
`;
}

/** The colours the resources name: the splash background and an adaptive icon's background colour. */
export function androidColors(config: Pick<AndroidConfig, "adaptiveIcon" | "splash">): string | undefined {
  const colors = [
    ...config.splash ? [["tarve_splash_background", config.splash.background]] : [],
    ...config.adaptiveIcon?.background.startsWith("#") ? [["tarve_icon_background", config.adaptiveIcon.background]] : [],
  ];
  if (!colors.length) return undefined;
  return `<?xml version="1.0" encoding="utf-8"?>
<resources>
${colors.map(([name, value]) => `  <color name="${name}">${value!.toUpperCase().replace("#", "#FF")}</color>`).join("\n")}
</resources>
`;
}

/** mipmap-anydpi-v26/ic_launcher.xml: the adaptive icon's layers (drawable-nodpi/tarve_icon_*.png, or the background colour). */
export function androidAdaptiveIcon(icon: AndroidAdaptiveIcon): string {
  const background = icon.background.startsWith("#") ? "@color/tarve_icon_background" : "@drawable/tarve_icon_background";
  return `<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
  <background android:drawable="${background}"/>
  <foreground android:drawable="@drawable/tarve_icon_foreground"/>${icon.monochrome ? `
  <monochrome android:drawable="@drawable/tarve_icon_monochrome"/>` : ""}
</adaptive-icon>
`;
}

/**
 * The APK's resources besides the notification icon: the theme (with the splash on Android 12+),
 * the colours it names, and the launcher icon: the app icon as a bitmap and, configured, the
 * adaptive icon over it (Android 8+, every device Tarve runs on).
 */
export function writeAndroidResources(resources: string, config: Pick<AndroidConfig, "adaptiveIcon" | "splash">, png: Uint8Array | undefined): void {
  const write = (directory: string, name: string, data: string | Uint8Array) => {
    mkdirSync(join(resources, directory), { recursive: true });
    writeFileSync(join(resources, directory, name), data);
  };
  write("values", "styles.xml", androidTheme(config.splash));
  const colors = androidColors(config);
  if (colors) write("values", "colors.xml", colors);
  if (config.splash) {
    write("values-v31", "styles.xml", androidSplashTheme(config.splash));
    if (config.splash.icon) write("drawable-nodpi", "tarve_splash_icon.png", readFileSync(config.splash.icon));
  }
  if (png) write("mipmap", "ic_launcher.png", png);
  const adaptive = config.adaptiveIcon;
  if (adaptive) {
    write("mipmap-anydpi-v26", "ic_launcher.xml", androidAdaptiveIcon(adaptive));
    write("drawable-nodpi", "tarve_icon_foreground.png", readFileSync(adaptive.foreground));
    if (!adaptive.background.startsWith("#")) write("drawable-nodpi", "tarve_icon_background.png", readFileSync(adaptive.background));
    if (adaptive.monochrome) write("drawable-nodpi", "tarve_icon_monochrome.png", readFileSync(adaptive.monochrome));
  }
}

export function isGoApp(entrypoint: string): boolean {
  const path = resolve(entrypoint);
  if (path.endsWith(".go")) return true;
  return existsSync(path) && statSync(path).isDirectory() && readdirSync(path).some(name => name.endsWith(".go"));
}

/** A Go app's main package directory: the entry, or the .go file's. */
export function goPackageDirectory(entrypoint: string): string {
  const path = resolve(entrypoint);
  return path.endsWith(".go") ? dirname(path) : path;
}

/** The go command's target for an ABI. */
export function goTarget(abi: AndroidAbi): { GOOS: string; GOARCH: string; CGO_ENABLED: string } {
  return { GOOS: "android", GOARCH: abi === "arm64-v8a" ? "arm64" : "amd64", CGO_ENABLED: "1" };
}

/** A Go app's APK entries: its libtarveapp.so per ABI and, in a dev APK, the marker that makes it load a pushed one instead. */
export function goAppEntries(libraries: Partial<Record<AndroidAbi, string>>, dev: boolean | undefined): ZipEntry[] {
  const entries = Object.entries(libraries).map(([abi, library]) => zipEntry(`lib/${abi}/libtarveapp.so`, readFileSync(library!), false));
  if (dev) entries.push(zipEntry("assets/tarve/dev", new Uint8Array(), false));
  return entries;
}

/** The Go app as libtarveapp.so: its main package plus an exported TarveAndroidMain that runs main(). */
export function buildGo(entrypoint: string, abi: AndroidAbi, output: string, temporary: string): void {
  const directory = goPackageDirectory(entrypoint);
  const { clang } = ndkTools();
  const triple = abi === "arm64-v8a" ? "aarch64-linux-android" : "x86_64-linux-android";
  const entry = join(temporary, `tarve_android_main_${abi}.go`);
  writeFileSync(entry, [
    "//go:build android",
    "",
    "package main",
    "",
    "import \"C\"",
    "",
    "// TarveAndroidMain is what the Tarve runtime's android_main calls (native/src/android.rs).",
    "//",
    "//export TarveAndroidMain",
    "func TarveAndroidMain() { main() }",
    "",
  ].join("\n"));
  const overlay = join(temporary, `overlay-${abi}.json`);
  writeFileSync(overlay, JSON.stringify({ Replace: { [join(directory, "zz_tarve_android_main.go")]: entry } }));
  execFileSync("go", ["build", "-buildmode=c-shared", "-trimpath", "-ldflags=-s -w", `-overlay=${overlay}`, "-o", output, "."], {
    cwd: directory,
    stdio: ["ignore", "inherit", "inherit"],
    env: {
      ...process.env,
      ...goTarget(abi),
      CC: `"${clang}" --target=${triple}${MIN_SDK}`,
      CGO_LDFLAGS: "-Wl,-soname,libtarveapp.so",
    },
  });
}

function nativeLibrary(options: AndroidBuildOptions, abi: AndroidAbi): string {
  const directory = options.nativeDirectory !== undefined ? resolve(options.nativeDirectory) : androidRuntimeDirectory();
  const fix = `npm install @tarve/core brings it (its ${ANDROID_RUNTIME_PACKAGE} dependency); in a source checkout build it with \`bun run build:native:android\` (cargo-ndk and the Android NDK)`;
  if (directory === undefined) throw new Error(`Tarve native library missing for ${abi}: ${ANDROID_RUNTIME_PACKAGE} is not installed. ${fix}.`);
  const library = join(directory, abi, "libtarve_native.so");
  if (!existsSync(library)) throw new Error(`Tarve native library missing for ${abi}: ${library}. ${fix}.`);
  return library;
}

/**
 * The dex files (classes.dex, then classes2.dex… once past one file's limits) with the runtime's
 * Java side (packages/core/android/java), plugins' Java `sources` (with the R classes aapt2
 * generated into `generated`) and their library `jars`. javac against the platform's
 * android.jar, then d8 from the build-tools.
 */
function compileJava(options: { javac: string; java: string; tools: string; androidJar: string; temporary: string; sources?: readonly string[]; jars?: readonly string[]; generated?: string }): ZipEntry[] {
  const files: string[] = [];
  const walk = (directory: string) => {
    for (const name of readdirSync(directory)) {
      const path = join(directory, name);
      if (statSync(path).isDirectory()) walk(path);
      else if (name.endsWith(".java")) files.push(path);
    }
  };
  for (const directory of [join(import.meta.dirname, "android/java"), ...options.sources ?? [], ...options.generated ? [options.generated] : []]) {
    if (!existsSync(directory)) throw new Error(`Java sources not found: ${directory}`);
    walk(directory);
  }
  const jars = options.jars ?? [];
  const classes = join(options.temporary, "classes");
  const dex = join(options.temporary, "dex");
  mkdirSync(classes, { recursive: true });
  mkdirSync(dex, { recursive: true });
  const run = (command: string, args: string[], what: string) => {
    try {
      execFileSync(command, args, { stdio: "pipe" });
    } catch (error) {
      const failure = error as { stdout?: Uint8Array; stderr?: Uint8Array };
      throw new Error(`${what} failed: ${String(failure.stderr?.length ? failure.stderr : failure.stdout ?? error)}`);
    }
  };
  // Argument files: libraries' jars and R classes run past Windows' command-line length.
  const quoted = (value: string) => `"${value.replaceAll("\\", "/")}"`;
  const javacArguments = join(options.temporary, "javac.args");
  writeFileSync(javacArguments, [
    "-source", "8", "-target", "8", "-Xlint:-options", "-encoding", "UTF-8", "-bootclasspath", quoted(options.androidJar),
    ...jars.length ? ["-classpath", quoted(jars.join(delimiter))] : [], "-d", quoted(classes), ...files.map(quoted),
  ].join("\n"));
  run(options.javac, [`@${javacArguments}`], "javac");
  const compiled: string[] = [];
  const collect = (directory: string) => {
    for (const name of readdirSync(directory)) {
      const path = join(directory, name);
      if (statSync(path).isDirectory()) collect(path);
      else if (name.endsWith(".class")) compiled.push(path);
    }
  };
  collect(classes);
  const inputs = join(options.temporary, "d8.args");
  writeFileSync(inputs, [...compiled, ...jars].join("\n"));
  run(options.java, ["-cp", join(options.tools, "lib", "d8.jar"), "com.android.tools.r8.D8", "--release", "--min-api", String(MIN_SDK), "--lib", options.androidJar, "--output", dex, `@${inputs}`], "d8");
  return readdirSync(dex)
    .filter(name => /^classes\d*\.dex$/.test(name))
    .sort((a, b) => Number(/\d+/.exec(a)?.[0] ?? 1) - Number(/\d+/.exec(b)?.[0] ?? 1))
    .map(name => zipEntry(name, readFileSync(join(dex, name)), true));
}
const BUNDLETOOL_VERSION = "1.18.1";

/** bundletool-all.jar: `explicit`, TARVE_BUNDLETOOL, else the pinned release from GitHub, downloaded once into the Tarve cache. */
export async function bundletoolJar(explicit?: string): Promise<string> {
  const configured = explicit ?? process.env.TARVE_BUNDLETOOL;
  if (configured) {
    if (!existsSync(configured)) throw new Error(`bundletool not found: ${configured}`);
    return resolve(configured);
  }
  const name = `bundletool-all-${BUNDLETOOL_VERSION}.jar`;
  const cached = join(cacheRoot(), "bundletool", name);
  if (existsSync(cached)) return cached;
  const url = `https://github.com/google/bundletool/releases/download/${BUNDLETOOL_VERSION}/${name}`;
  const response = await fetch(url);
  if (!response.ok) throw new Error(`Could not download bundletool from ${url}: HTTP ${response.status}. Set TARVE_BUNDLETOOL to a bundletool-all jar.`);
  mkdirSync(dirname(cached), { recursive: true });
  const partial = `${cached}.${process.pid}.partial`;
  writeFileSync(partial, new Uint8Array(await response.arrayBuffer()));
  renameSync(partial, cached);
  return cached;
}

/**
 * The bundletool module layout from the proto-format link and the APK entries: the manifest
 * under manifest/, classes.dex under dex/, resources.pb, res/, assets/ and lib/ as they are.
 */
export function appBundleModule(base: readonly ZipEntry[], entries: readonly ZipEntry[]): ZipEntry[] {
  const rename = (entry: ZipEntry): ZipEntry => entry.name === "AndroidManifest.xml" ? { ...entry, name: "manifest/AndroidManifest.xml" }
    : /^classes\d*\.dex$/.test(entry.name) ? { ...entry, name: `dex/${entry.name}` }
    : entry;
  return [...base, ...entries].map(rename);
}

/** `bundletool build-bundle`, then jarsigner with the same key an APK would get. */
async function packAppBundle(options: {
  base: ZipEntry[]; entries: ZipEntry[]; temporary: string; outfile: string; java: string; jarsigner: string; bundletool: string; extractNativeLibs: boolean;
  key: { keystore: string; password: string; alias: string; keyPassword: string };
}): Promise<void> {
  const module = join(options.temporary, "base.zip");
  writeFileSync(module, writeZip(appBundleModule(options.base, options.entries), () => 4));
  // Native libraries stay uncompressed and 16 KB aligned in the APKs Play generates (Android 15 devices),
  // except with a Bun app, whose executable must be extracted to run.
  const config = join(options.temporary, "BundleConfig.json");
  writeFileSync(config, JSON.stringify({
    optimizations: { uncompressNativeLibraries: options.extractNativeLibs ? { enabled: false } : { enabled: true, alignment: "PAGE_ALIGNMENT_16K" } },
    compression: { uncompressedGlob: ["assets/tarve/files/**.png", "assets/tarve/files/**.jpg", "assets/tarve/files/**.jpeg", "assets/tarve/files/**.webp", "assets/tarve/files/**.gif", "assets/tarve/files/**.woff", "assets/tarve/files/**.woff2"] },
  }));
  const unsigned = join(options.temporary, "unsigned.aab");
  try {
    execFileSync(options.java, ["-jar", options.bundletool, "build-bundle", `--modules=${module}`, `--config=${config}`, `--output=${unsigned}`], { stdio: "pipe" });
  } catch (error) {
    throw new Error(`bundletool build-bundle failed: ${String((error as { stderr?: Uint8Array }).stderr ?? error)}`);
  }
  mkdirSync(dirname(options.outfile), { recursive: true });
  rmSync(options.outfile, { force: true });
  try {
    execFileSync(options.jarsigner, [
      "-keystore", options.key.keystore, "-storepass:env", "TARVE_AAB_KS_PASS", "-keypass:env", "TARVE_AAB_KEY_PASS",
      "-signedjar", options.outfile, unsigned, options.key.alias,
    ], { stdio: "pipe", env: { ...process.env, TARVE_AAB_KS_PASS: options.key.password, TARVE_AAB_KEY_PASS: options.key.keyPassword } });
  } catch (error) {
    const failure = error as { stdout?: Uint8Array; stderr?: Uint8Array };
    throw new Error(`jarsigner failed: ${String(failure.stderr?.length ? failure.stderr : failure.stdout ?? error)}`);
  }
}
/** Bun's `--compile` target for an ABI: Bun runs on Android (Bionic) since 1.4. */
const BUN_ANDROID_TARGETS: Record<AndroidAbi, string> = { "arm64-v8a": "bun-linux-arm64-android", x86_64: "bun-linux-x64-android" };

/**
 * `--runtime bun`: the app compiled into a Bun executable for Android, packed as
 * lib/<abi>/libtarvebun.so. The activity starts it and serves the C ABI over a socket
 * (native/src/android/bun_host.rs, src/bridge/remote.ts). Needs Bun to build.
 */
async function compileBunApp(options: AndroidBuildOptions, abi: AndroidAbi, outfile: string, define: Record<string, string>, plugins: readonly PluginNativeEmbed[]): Promise<void> {
  if (!process.versions.bun) throw new Error("Android builds with --runtime bun need Bun: run them with bunx tarve (or bun run).");
  const { frameworkPlugins } = await import("./framework-plugins");
  const sourceDirectory = join(import.meta.dirname, "src");
  const repositorySource = existsSync(join(sourceDirectory, "index.ts"));
  const runtime: import("bun").BunPlugin = {
    name: "tarve-android-bun-runtime",
    setup(builder) {
      if (repositorySource) {
        builder.onResolve({ filter: /^tarve$/ }, () => ({ path: join(sourceDirectory, "index.ts") }));
        builder.onResolve({ filter: /^tarve\/jsx-runtime$/ }, () => ({ path: join(sourceDirectory, "jsx-runtime.ts") }));
        builder.onResolve({ filter: /^tarve\/jsx-dev-runtime$/ }, () => ({ path: join(sourceDirectory, "jsx-dev-runtime.ts") }));
      }
      if (options.compileJsx) {
        builder.onLoad({ filter: /\.[jt]sx$/ }, async args => {
          if (/[\\/]node_modules[\\/]/.test(args.path) || args.path.startsWith(sourceDirectory)) return undefined;
          const { compileJsx } = await import("./jsx-compile");
          return { contents: (await compileJsx(readFileSync(args.path, "utf8"))).code, loader: args.path.endsWith(".jsx") ? "jsx" : "tsx" };
        });
      }
      // The library lives in the activity's process, reached through TARVE_ANDROID_BRIDGE_FD.
      builder.onResolve({ filter: /^#tarve\/runtime$/ }, () => ({ path: "runtime", namespace: "tarve-android" }));
      builder.onLoad({ filter: /^runtime$/, namespace: "tarve-android" }, () => ({
        loader: "ts",
        // Plugin libraries are extracted beside the executable (extractNativeLibs), in the app's native library directory.
      contents: [
        ...plugins.length ? [`import { dirname, join } from "node:path";`] : [],
        `export function nativePath() { return process.env.TARVE_NATIVE ?? "libtarve_native.so"; }`,
        ...pluginNativeRuntimeLines(plugins, "executable"),
      ].join("\n"),
      }));
    },
  };
  const result = await Bun.build({
    entrypoints: [resolve(options.entrypoint)],
    target: "bun",
    plugins: [runtime, ...await frameworkPlugins<import("bun").BunPlugin>(resolve(options.entrypoint))],
    define: { "process.env.NODE_ENV": JSON.stringify("production"), ...define },
    minify: true,
    compile: { target: BUN_ANDROID_TARGETS[abi] as "bun-linux-x64", outfile, autoloadDotenv: false, autoloadBunfig: false },
  });
  if (!result.success) throw new AggregateError(result.logs, "Could not compile the Tarve application for Android");
}



/** The release keystore `explicit` or TARVE_ANDROID_KEYSTORE names, with its passwords; undefined for the debug keystore. */
export function releaseKey(explicit?: string): { keystore: string; password: string; alias: string; keyPassword: string } | undefined {
  const keystore = explicit ?? process.env.TARVE_ANDROID_KEYSTORE;
  if (!keystore) return undefined;
  const password = process.env.TARVE_ANDROID_KEYSTORE_PASSWORD;
  if (!password) throw new Error("TARVE_ANDROID_KEYSTORE_PASSWORD is required with a release keystore.");
  return { keystore: resolve(keystore), password, alias: process.env.TARVE_ANDROID_KEY_ALIAS ?? "release", keyPassword: process.env.TARVE_ANDROID_KEY_PASSWORD ?? password };
}

function signingKey(keytool: string, explicit?: string): { keystore: string; password: string; alias: string; keyPassword: string } {
  const release = releaseKey(explicit);
  if (release) return release;
  const debug = join(homedir(), ".android", "debug.keystore");
  if (!existsSync(debug)) {
    mkdirSync(dirname(debug), { recursive: true });
    execFileSync(keytool, [
      "-genkeypair", "-keystore", debug, "-storepass", "android", "-alias", "androiddebugkey", "-keypass", "android",
      "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000", "-dname", "CN=Android Debug,O=Android,C=US",
    ], { stdio: "pipe" });
  }
  return { keystore: debug, password: "android", alias: "androiddebugkey", keyPassword: "android" };
}

export async function buildAndroid(options: AndroidBuildOptions): Promise<string> {
  const abis = abisOf(options.target);
  const go = isGoApp(options.entrypoint);
  const rust = options.rust;
  const sdk = androidSdk();
  const tools = buildTools(sdk);
  const androidJar = platformJar(sdk);
  const { java, keytool, javac, jarsigner } = jdk();
  const format: AndroidFormat = options.format ?? (options.outfile?.toLowerCase().endsWith(".aab") ? "aab" : "apk");
  if (format !== "apk" && format !== "aab") throw new TypeError(`Unknown Android format: ${String(format)}. Expected apk or aab.`);
  const bundle = format === "aab";
  const runtime: AndroidRuntime = options.runtime ?? "quickjs";
  if (runtime !== "quickjs" && runtime !== "bun") throw new TypeError(`Unknown Android runtime: ${String(runtime)}. Expected quickjs or bun.`);
  if (rust && options.runtime !== undefined) throw new Error("A Rust app runs no JavaScript on Android: drop --runtime.");
  const bun = runtime === "bun" && !go;
  const config = androidConfig(options.entrypoint);
  const permissions = [...config.permissions, ...options.permissions ?? []];
  const bundletool = bundle ? await bundletoolJar(options.bundletool) : undefined;
  const libraries = rust ? Object.entries(rust.libraries) as [AndroidAbi, string][] : abis.map(abi => [abi, nativeLibrary(options, abi)] as const);
  const { metadata, images, define } = buildMetadata(options.entrypoint, metadataOverrides(options as BuildOptions));
  const outfile = resolve(options.outfile ?? `dist/${metadata.name}.${format}`);
  const packageName = androidPackageName(metadata.appId, metadata.name);

  // Go and Rust apps load no JavaScript plugins.
  const pluginNatives = go || rust ? [] : options.pluginNatives ?? androidPluginNatives(options.entrypoint, abis);
  const pluginManifest = go || rust ? undefined : androidPluginManifest(options.entrypoint);
  const plugins = pluginNatives.map(planned => planned.embed);
  const temporary = mkdtempSync(join(tmpdir(), "tarve-android-build-"));
  try {
    const entries: ZipEntry[] = [];
    if (go) {
      const goLibraries: Partial<Record<AndroidAbi, string>> = {};
      for (const abi of abis) {
        let library = options.goLibraries?.[abi];
        if (!library) {
          library = join(temporary, abi, "libtarveapp.so");
          mkdirSync(dirname(library), { recursive: true });
          buildGo(options.entrypoint, abi, library, temporary);
        }
        goLibraries[abi] = library;
      }
      entries.push(...goAppEntries(goLibraries, options.dev));
    } else if (bun) {
      for (const abi of abis) {
        const executable = join(temporary, abi, "libtarvebun.so");
        mkdirSync(dirname(executable), { recursive: true });
        await compileBunApp(options, abi, executable, define, plugins);
        // Compressed: the package manager extracts it (extractNativeLibs) so it can run.
        entries.push(zipEntry(`lib/${abi}/libtarvebun.so`, readFileSync(executable), true));
      }
    } else if (!rust) {
      const { bundle, assets } = options.bundled ?? await bundleAndroidJs(options as BuildOptions, define, temporary, plugins);
      if (options.dev) entries.push(zipEntry("assets/tarve/dev", new Uint8Array(), false));
      if (process.env.TARVE_ANDROID_DEBUG) writeFileSync(process.env.TARVE_ANDROID_DEBUG, readFileSync(bundle));
      entries.push(zipEntry("assets/tarve/app.js", readFileSync(bundle), true));
      entries.push(zipEntry("assets/tarve/files.json", new TextEncoder().encode(JSON.stringify(assets.map(asset => ({ name: asset.name, size: asset.data.length })))), true));
      for (const asset of assets) entries.push(zipEntry(`assets/tarve/files/${asset.name}`, asset.data, !/\.(?:png|jpe?g|webp|gif|woff2?)$/i.test(asset.name)));
    }
    for (const [abi, library] of libraries) entries.push(zipEntry(`lib/${abi}/libtarve_native.so`, readFileSync(library), false));
    // Plugins' native libraries (ctx.loadLibrary), stored like the runtime; Bun's are extracted with its executable.
    for (const { abi, embed } of pluginNatives) entries.push(zipEntry(`lib/${abi}/${embed.fileName}`, readFileSync(embed.path), bun));
    const aapt2 = join(tools, exe("aapt2"));
    // Plugins' Android libraries (tarve.android.libraries): code, resources, assets, native libraries and manifests.
    const libraryParts = pluginManifest?.libraries.length ? await androidLibraryParts(pluginManifest.libraries, { temporary, aapt2, abis }) : undefined;
    if (libraryParts) entries.push(...libraryParts.entries);
    const appPermissions = [...permissions, ...pluginManifest?.permissions ?? [], ...libraryParts?.permissions ?? []];

    // Manifest and the launcher icon through aapt2.
    const manifest = join(temporary, "AndroidManifest.xml");
    writeFileSync(manifest, androidManifest({
      packageName,
      label: metadata.name,
      versionCode: androidVersionCode(metadata.version),
      versionName: metadata.version ?? "1.0",
      icon: !!images?.png || !!config.adaptiveIcon,
      permissions: appPermissions,
      manifestEntries: libraryParts
        ? withoutGrantedPermissions(mergeManifestEntries([...pluginManifest!.manifest, ...libraryParts.manifest]), [...DEFAULT_ANDROID_PERMISSIONS, ...appPermissions.map(name => androidPermissionName(name.replaceAll("${applicationId}", packageName)))])
        : pluginManifest?.manifest,
      applicationEntries: libraryParts ? mergeManifestEntries([...pluginManifest!.application, ...libraryParts.application]) : pluginManifest?.application,
      cleartextTraffic: config.cleartextTraffic,
      bundle,
      extractNativeLibs: bun,
      appLinks: config.appLinks,
      shareTargets: config.shareTargets,
      debuggable: options.dev,
      haptics: rust ? usesHaptics(rust.source, "rust") : usesHaptics(go ? goSource(options.entrypoint) : await appSource(options.entrypoint), go ? "go" : "js"),
      ...(({ protocols, fileTypes }) => ({ protocols, fileTypes }))(resolveAppAssociations(options.entrypoint, { protocols: options.protocols })),
    }));
    const resources = join(temporary, "res");
    writeAndroidResources(resources, config, images?.png);
    // The status bar draws a notification's small icon from its alpha only: a colored launcher
    // icon would be a white square, so notifications get a white-on-transparent one.
    mkdirSync(join(resources, "drawable"), { recursive: true });
    if (config.notificationIcon) writeFileSync(join(resources, "drawable", "tarve_notification.png"), readFileSync(config.notificationIcon));
    else writeFileSync(join(resources, "drawable", "tarve_notification.xml"), NOTIFICATION_ICON);
    const compiled = join(temporary, "res.zip");
    execFileSync(aapt2, ["compile", "--dir", resources, "-o", compiled], { stdio: "pipe" });
    // Libraries' resources are overlays, and aapt2 writes the R classes their code reads.
    const generated = libraryParts?.rPackages.length ? join(temporary, "generated") : undefined;
    const libraryLink = libraryParts ? [
      ...libraryParts.resources.length ? ["--auto-add-overlay", ...libraryParts.resources.flatMap(zip => ["-R", zip])] : [],
      ...generated ? ["--java", generated, "--extra-packages", libraryParts.rPackages.join(":")] : [],
    ] : [];
    // An App Bundle takes the manifest and resources in protobuf form.
    const link = ["link", "-o", join(temporary, "base.apk"), "-I", androidJar, "--manifest", manifest, ...bundle ? ["--proto-format"] : [], compiled, ...libraryLink];
    try {
      execFileSync(aapt2, link, { stdio: "pipe" });
    } catch (error) {
      throw new Error(`aapt2 link failed: ${String((error as { stderr?: Uint8Array }).stderr ?? error)}`);
    }
    entries.push(...compileJava({ javac, java, tools, androidJar, temporary, sources: pluginManifest?.java, jars: libraryParts?.jars, generated }));
    const base = readZip(readFileSync(join(temporary, "base.apk")));
    if (bundle) {
      const key = signingKey(keytool, options.keystore);
      await packAppBundle({ base, entries, temporary, outfile, java, jarsigner, bundletool: bundletool!, key, extractNativeLibs: bun });
      return outfile;
    }
    const unsigned = join(temporary, "unsigned.apk");
    // Shared libraries at 16 KB pages (Android 15 devices), everything else stored at 4 bytes.
    writeFileSync(unsigned, writeZip([...base, ...entries], name => name.endsWith(".so") ? 16384 : 4));

    const key = signingKey(keytool, options.keystore);
    mkdirSync(dirname(outfile), { recursive: true });
    rmSync(outfile, { force: true });
    try {
      execFileSync(java, [
        "-jar", join(tools, "lib", "apksigner.jar"), "sign",
        "--ks", key.keystore, "--ks-pass", "env:TARVE_APK_KS_PASS", "--ks-key-alias", key.alias, "--key-pass", "env:TARVE_APK_KEY_PASS",
        "--min-sdk-version", String(MIN_SDK), "--out", outfile, unsigned,
      ], { stdio: "pipe", env: { ...process.env, TARVE_APK_KS_PASS: key.password, TARVE_APK_KEY_PASS: key.keyPassword } });
    } catch (error) {
      throw new Error(`apksigner failed: ${String((error as { stderr?: Uint8Array }).stderr ?? error)}`);
    }
    rmSync(`${outfile}.idsig`, { force: true });
    return outfile;
  } finally {
    if (options.compileJsx) await (await import("./jsx-compile")).closeJsxCompiler();
    rmSync(temporary, { recursive: true, force: true });
  }
}
