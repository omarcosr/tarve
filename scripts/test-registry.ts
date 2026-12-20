// Every smoke and parity scenario the test runner (scripts/test-runner.ts) knows about.
// Each one is the bare script (no `bun run build:native &&` prefix): the runner builds the
// native library and sets up the examples once for the whole selection instead.
//
// Tags in OPT_IN_TAGS (manual, android) are left out unless asked for by tag or --only:
// they need a person, an emulator or a device.

export type HostPlatform = "win32" | "linux" | "darwin";

export interface Scenario {
  name: string;
  /** argv; a leading "bun" runs with the current Bun executable. */
  command: string[];
  tags: string[];
  /** Runs `bun run build:native` first (once per run). */
  needsNative: boolean;
  /** Runs `bun run setup:examples` first (once per run). */
  needsExamples: boolean;
  /** Hosts it runs on; undefined means every desktop host. */
  platforms?: HostPlatform[];
  /** Further root package scripts it needs first (run once per run, in registry order). */
  setup?: string[];
  /**
   * Drives the real keyboard or mouse (keybd_event, SendInput, a cursor drag), which only
   * reaches a foreground window: skipped while TARVE_BACKGROUND is on (the default), like
   * `bun run verify` does for smoke:accessibility. Run with TARVE_BACKGROUND=0 to include it.
   */
  foreground?: boolean;
  /** Environment set for this scenario only, over the runner's (e.g. TARVE_BACKGROUND=0). */
  env?: Record<string, string>;
  /** The root package.json script with the same scenario, when there is one. */
  script?: string;
  timeoutMs?: number;
  /** A failure already known (and why): reported as KNOWN-FAIL, it does not fail the run. */
  knownFailure?: string;
}

export const OPT_IN_TAGS = ["manual", "android"] as const;
export const DEFAULT_TIMEOUT_MS = 10 * 60_000;
/** Scenarios tagged slow (runtime builds, packaging, the txiki apps) get longer. */
export const SLOW_TIMEOUT_MS = 40 * 60_000;

export function timeoutFor(scenario: Scenario): number {
  return scenario.timeoutMs ?? (scenario.tags.includes("slow") ? SLOW_TIMEOUT_MS : DEFAULT_TIMEOUT_MS);
}

type Options = Partial<Omit<Scenario, "name" | "command" | "tags">>;

const WIN: HostPlatform[] = ["win32"];
const ON_SCREEN = { TARVE_BACKGROUND: "0" };

function bun(name: string, file: string, tags: string[], options: Options & { args?: string[] } = {}): Scenario {
  const { args = [], ...rest } = options;
  const windowsOnly = rest.platforms?.length === 1 && rest.platforms[0] === "win32";
  return {
    name,
    command: ["bun", file, ...args],
    tags: windowsOnly && !tags.includes("windows-only") ? [...tags, "windows-only"] : tags,
    needsNative: rest.needsNative ?? true,
    needsExamples: rest.needsExamples ?? false,
    ...rest,
  };
}

const ex = { needsExamples: true } as const;
const plain = { needsNative: false } as const;

export const SCENARIOS: Scenario[] = [
  // UI and widgets
  bun("smoke", "scripts/smoke.ts", ["ui", "examples"], { ...ex, script: "smoke" }),
  bun("controls", "scripts/smoke-controls.ts", ["ui", "controls", "examples"], { ...ex, script: "smoke:controls" }),
  bun("virtual-list", "scripts/smoke-virtual-list.ts", ["ui", "layout", "examples"], { ...ex, script: "smoke:virtual-list" }),
  bun("diff-example", "scripts/smoke-diff-example.ts", ["ui", "examples"], ex),
  bun("studio", "scripts/smoke-studio.tsx", ["ui", "examples"], { ...ex, script: "smoke:studio" }),
  bun("slider", "scripts/smoke-slider.tsx", ["ui", "controls"], { script: "smoke:slider" }),
  // SendInput's drags, double clicks and keys, which only reach the foreground window.
  bun("data-grid", "scripts/smoke-data-grid.tsx", ["ui", "controls", "os-input"], { platforms: WIN, foreground: true, script: "smoke:data-grid" }),
  bun("motion", "scripts/smoke-motion.tsx", ["ui", "motion"], { script: "smoke:motion" }),
  // Text
  bun("rich-content", "scripts/smoke-rich-content.ts", ["text", "ui"], { script: "smoke:rich-content" }),
  bun("input-align", "scripts/smoke-input-align.tsx", ["text", "input"], { script: "smoke:input-align" }),
  bun("editor", "scripts/smoke-editor.tsx", ["text", "input"], { script: "smoke:editor" }),
  bun("scripted-input", "scripts/smoke-scripted-input.tsx", ["input", "clipboard"], { script: "smoke:scripted-input" }),
  bun("editor-minimal", "scripts/smoke-editor-minimal.tsx", ["text", "input", "examples"], { ...ex, platforms: WIN, script: "smoke:editor-minimal" }),
  bun("text", "scripts/smoke-text.tsx", ["text", "examples"], { ...ex, script: "smoke:text" }),
  bun("html", "scripts/smoke-html.tsx", ["text", "html", "examples"], { ...ex, script: "smoke:html" }),
  // Rendering, frames and parity
  bun("steady-frames", "scripts/smoke-steady-frames.tsx", ["render", "perf"], { script: "smoke:steady-frames" }),
  bun("emoji-cache", "scripts/smoke-emoji-cache.tsx", ["render", "text"], { platforms: WIN }),
  bun("idle", "scripts/smoke-idle.tsx", ["render", "perf"], { script: "smoke:idle" }),
  bun("renderer-parity", "scripts/renderer-parity.tsx", ["render", "parity"], { script: "test:renderer-parity" }),
  bun("css-layout", "scripts/css-layout-parity.ts", ["layout", "parity"], { ...ex, args: ["check"], script: "test:css-layout" }),
  bun("canvas", "scripts/canvas-parity.ts", ["canvas", "parity"], { ...ex, args: ["check"], script: "test:canvas" }),
  bun("remote-image", "scripts/smoke-remote-image.tsx", ["image", "network"], { script: "smoke:remote-image" }),
  bun("maps", "plugins/maps/scripts/smoke.tsx", ["plugins", "image", "network"], { script: "smoke:maps" }),
  bun("animated-image", "scripts/smoke-animated-image.tsx", ["image", "render", "motion"], { script: "smoke:animated-image" }),
  // Glass
  bun("glass", "scripts/smoke-glass.tsx", ["glass", "render"], { script: "smoke:glass" }),
  bun("glass-reuse", "scripts/smoke-glass-reuse.tsx", ["glass", "render"], { script: "smoke:glass-reuse" }),
  bun("translucent", "scripts/smoke-translucent.tsx", ["glass", "window"], { platforms: WIN, script: "smoke:translucent" }),
  // Windows and window chrome
  bun("windows", "scripts/smoke-windows.tsx", ["window"], { script: "smoke:windows" }),
  bun("hidden", "scripts/smoke-hidden.tsx", ["window"], { script: "smoke:hidden" }),
  bun("minimized", "scripts/smoke-minimized.tsx", ["window"], { script: "smoke:minimized" }),
  bun("minimized-frameless", "scripts/smoke-minimized.tsx", ["window"], { args: ["--frameless"], script: "smoke:minimized" }),
  // Reads the real window rect after Win32 moves: a background (off-screen) window has none.
  bun("window-state", "scripts/smoke-window-state.tsx", ["window"], { platforms: WIN, env: ON_SCREEN, script: "smoke:window-state" }),
  bun("menu-bar", "scripts/smoke-menu-bar.tsx", ["window", "os-input"], { platforms: WIN, foreground: true, script: "smoke:menu-bar" }),
  // @tarve/documents: its File menu from the keyboard and its save-changes task dialog (UI Automation).
  bun("documents", "scripts/smoke-documents.tsx", ["window", "os-input", "documents"], { platforms: WIN, foreground: true, script: "smoke:documents" }),
  bun("raw-keys", "scripts/smoke-raw-keys.tsx", ["text", "input", "os-input"], { platforms: WIN, foreground: true, script: "smoke:raw-keys" }),
  // SendInput into another process's foreground window while the app's own stays hidden.
  bun("global-hotkeys", "scripts/smoke-global-hotkeys.tsx", ["hotkeys", "os-input"], { platforms: WIN, foreground: true, script: "smoke:global-hotkeys" }),
  bun("app-icon", "scripts/smoke-app-icon.tsx", ["window"], { platforms: WIN, script: "smoke:app-icon" }),
  bun("window-os", "scripts/smoke-window-os.tsx", ["window", "os-input"], { foreground: true, script: "smoke:window-os" }),
  bun("lifecycle", "scripts/smoke-lifecycle.tsx", ["window", "runtime"], { platforms: ["win32", "linux"], script: "smoke:lifecycle" }),
  bun("file-drop", "scripts/smoke-file-drop.tsx", ["window", "input", "os-input"], { platforms: WIN, foreground: true, script: "smoke:file-drop" }),
  bun("clipboard", "scripts/smoke-clipboard.tsx", ["runtime", "clipboard"], { platforms: WIN, script: "smoke:clipboard" }),
  // Explorer, the Recycle Bin and a subst drive; on Linux the FreeDesktop trash. macOS has no file services.
  bun("files", "scripts/smoke-files.tsx", ["files", "window"], { platforms: ["win32", "linux"], script: "smoke:files" }),
  // Checks the primary window is brought to the front, which a background window never is.
  bun("single-instance", "scripts/smoke-single-instance.tsx", ["window", "runtime"], { env: ON_SCREEN, script: "smoke:single-instance" }),
  bun("fatal-dialog", "scripts/smoke-fatal-dialog.ts", ["window", "runtime", "slow"], { ...plain, script: "smoke:fatal-dialog" }),
  {
    name: "accessibility",
    command: ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/smoke-accessibility.ps1"],
    tags: ["accessibility", "os-input", "windows-only", "slow"],
    needsNative: true, needsExamples: false, platforms: WIN, foreground: true, script: "smoke:accessibility",
  },
  // @tarve/ui-extra's input and command widgets through UI Automation, driven with real keys.
  {
    name: "ui-extra-accessibility",
    command: ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", "scripts/smoke-ui-extra-accessibility.ps1"],
    tags: ["accessibility", "ui", "ui-extra", "os-input", "windows-only"],
    needsNative: true, needsExamples: false, platforms: WIN, foreground: true, script: "smoke:ui-extra-accessibility",
  },
  // Tray and notifications
  bun("tray", "scripts/smoke-tray.tsx", ["tray"], { script: "smoke:tray" }),
  bun("menus", "scripts/smoke-menus.tsx", ["tray", "window"], { script: "smoke:menus" }),
  bun("menus-input", "scripts/smoke-menus-input.tsx", ["tray", "window", "os-input"], { platforms: WIN, foreground: true, script: "smoke:menus-input" }),
  bun("notify", "scripts/smoke-notify.tsx", ["tray", "notify"], { script: "smoke:notify" }),
  // Linux: under dbus-run-session (it reads the LauncherEntry update back with dbus-monitor).
  bun("taskbar", "scripts/smoke-taskbar.tsx", ["window", "notify"], { platforms: ["win32", "linux"], script: "smoke:taskbar" }),
  bun("system-state", "scripts/smoke-system-state.tsx", ["runtime", "system"], { platforms: ["win32", "linux"], script: "smoke:system-state" }),
  // Video, audio and surfaces (ffmpeg on PATH makes the clips)
  bun("video", "scripts/smoke-video.tsx", ["video", "ffmpeg", "slow"], { script: "smoke:video" }),
  // Their screenshots (video-layers/screen.ps1) press Alt to bring the window to the front.
  bun("video-layers", "scripts/smoke-video-layers.tsx", ["video", "ffmpeg"], { platforms: WIN, foreground: true, script: "smoke:video-layers" }),
  bun("video-formats", "scripts/smoke-video-formats.tsx", ["video", "ffmpeg"], { script: "smoke:video-formats" }),
  bun("video-idle", "scripts/smoke-video-idle.tsx", ["video", "ffmpeg", "slow"], { platforms: WIN, foreground: true }),
  bun("video-offscreen", "scripts/smoke-video-offscreen.tsx", ["video", "ffmpeg", "slow"], { platforms: WIN, foreground: true }),
  bun("video-remote", "scripts/smoke-video-remote.tsx", ["video", "ffmpeg", "network"]),
  bun("video-short-audio", "scripts/smoke-video-short-audio.tsx", ["video", "audio", "ffmpeg"]),
  bun("video-url", "scripts/smoke-video-url.tsx", ["video", "ffmpeg", "network"]),
  bun("media", "scripts/smoke-media.tsx", ["video", "audio"], { script: "smoke:media" }),
  // @tarve/plugin-video-render's scenarios on Node.js and txiki.js (Bun: bun run test:plugins video-render).
  bun("plugin-video-render", "plugins/video-render/scripts/runtimes-smoke.ts", ["plugin", "video", "runtime", "node", "txiki", "slow"], {
    platforms: ["win32", "linux"], setup: ["build:wasm", "build:plugin:video-render"], script: "smoke:plugin:video-render",
  }),
  // Same Alt-pressing screenshots.
  bun("surface", "scripts/smoke-surface.tsx", ["video", "surface"], { platforms: WIN, foreground: true, script: "smoke:surface" }),
  bun("surface-mpv", "scripts/smoke-surface-mpv.tsx", ["video", "surface", "slow"], { platforms: ["win32", "linux"], foreground: true, script: "smoke:surface-mpv" }),
  // Devtools and MCP
  bun("devtools", "scripts/smoke-devtools.ts", ["devtools", "slow"], { script: "smoke:devtools" }),
  bun("inspector", "scripts/smoke-inspector.ts", ["devtools"]),
  bun("mcp", "scripts/smoke-mcp.ts", ["mcp", "runtime"], { script: "smoke:mcp" }),
  bun("mcp-node", "scripts/smoke-mcp.ts", ["mcp", "runtime", "node"], { args: ["--node"], script: "smoke:mcp:node" }),
  bun("mcp-txiki", "scripts/smoke-mcp.ts", ["mcp", "runtime", "txiki", "slow"], { ...plain, args: ["--txiki"], script: "smoke:mcp:txiki" }),
  // Runtimes and FFI
  bun("txiki-shims", "scripts/smoke-txiki-shims.ts", ["runtime", "txiki"], { ...plain, script: "smoke:txiki-shims" }),
  bun("pointer-function", "scripts/smoke-pointer-function.ts", ["runtime", "ffi"], { ...plain, script: "smoke:pointer-function" }),
  bun("threadsafe", "scripts/smoke-threadsafe.ts", ["runtime", "ffi"], { ...plain, script: "smoke:threadsafe" }),
  bun("message-window", "scripts/smoke-message-window.ts", ["runtime", "ffi"], { ...plain, script: "smoke:message-window" }),
  bun("headless-runtimes", "scripts/smoke-headless-runtimes.ts", ["runtime", "headless", "txiki", "node", "slow"], { setup: ["build:wasm"], script: "smoke:headless-runtimes" }),
  bun("ui-extra-runtimes", "scripts/smoke-ui-extra-runtimes.ts", ["runtime", "headless", "ui-extra", "txiki", "node", "slow"], { setup: ["build:wasm"], script: "smoke:ui-extra-runtimes" }),
  bun("router-runtimes", "scripts/smoke-router-runtimes.ts", ["runtime", "router", "headless", "txiki", "node", "slow"], { setup: ["build:wasm"], script: "smoke:router-runtimes" }),
  bun("txiki-apps", "scripts/smoke-txiki-apps.ts", ["runtime", "txiki", "examples", "slow"], { ...ex, timeoutMs: 90 * 60_000, script: "smoke:txiki-apps" }),
  bun("runtime-parity", "scripts/smoke-runtime-parity.ts", ["runtime", "parity", "examples", "slow"], { ...ex, script: "smoke:runtime-parity" }),
  bun("svelte", "scripts/smoke-svelte.ts", ["svelte", "runtime"], { ...plain, script: "smoke:svelte" }),
  // @tarve/plugin-audio-capture over fake devices on Bun, a Node.js and a txiki.js executable.
  bun("audio-capture-runtimes", "plugins/audio-capture/scripts/runtime-parity.ts", ["plugins", "audio", "runtime", "node", "txiki", "slow"], { ...plain, script: "smoke:audio-capture-runtimes" }),
  bun("documents-runtimes", "scripts/smoke-documents-runtimes.ts", ["documents", "runtime", "node", "txiki", "slow"], { script: "smoke:documents-runtimes" }),
  // @tarve/plugin-lottie's scenarios on Node.js and txiki.js (Bun: bun run test:plugins lottie).
  bun("plugin-lottie", "plugins/lottie/scripts/runtimes-smoke.ts", ["plugin", "runtime", "node", "txiki", "slow"], {
    platforms: ["win32", "linux"], setup: ["build:plugin:lottie"], script: "smoke:plugin:lottie",
  }),
  // Official plugins: the fake sensors through @tarve/plugin-sensors on Bun, Node.js and txiki.js.
  bun("plugin-sensors", "plugins/sensors/scripts/runtime-smoke.ts", ["plugins", "runtime", "node", "txiki", "slow"], { ...plain, script: "smoke:plugin-sensors" }),
  // Registers real Task Scheduler tasks (\Tarve\<app>) or systemd user timers, which run the app
  // with no window: Windows needs the signed-in user's session, Linux a systemd user manager.
  bun("background-tasks", "plugins/background-tasks/scripts/smoke.ts", ["plugins", "runtime", "txiki", "node", "slow"], { platforms: ["win32", "linux"], script: "smoke:background-tasks" }),
  bun("svelte-input", "scripts/smoke-svelte-input.ts", ["svelte", "input", "os-input"], { ...plain, platforms: WIN, foreground: true, script: "smoke:svelte-input" }),
  // Plugins
  // Windows sends real keys (SendInput) to the foreground window; Linux scripts its input.
  bun("terminal", "scripts/smoke-terminal.tsx", ["plugins", "input", "os-input", "slow"], { platforms: ["win32", "linux"], foreground: true, setup: ["build:plugin-terminal"], script: "smoke:terminal" }),
  // Plugins: @tarve/plugin-camera over its fake cameras (the library is built by build:camera)
  bun("camera-runtimes", "plugins/camera/tests/runtimes.ts", ["plugins", "camera", "runtime", "node", "txiki", "slow"], { script: "test:camera:runtimes" }),
  bun("camera-preview", "plugins/camera/tests/preview.tsx", ["plugins", "camera", "surface"], { platforms: ["win32", "linux"], setup: ["build:camera"], script: "smoke:camera" }),
  // Windows: the composition swap chain is read from the screen, so the window comes to the front.
  bun("camera-preview-gpu", "plugins/camera/tests/preview.tsx", ["plugins", "camera", "surface"], { args: ["--gpu"], platforms: ["win32", "linux"], foreground: true, setup: ["build:camera"], script: "smoke:camera" }),
  // Packaging (smoke:package and node-package expect `bun run pack`; node-cli-package `bun run package:local`)
  bun("exe", "scripts/smoke-exe.ts", ["package", "slow"], { ...plain, script: "smoke:exe" }),
  bun("exe-txiki", "scripts/smoke-exe.ts", ["package", "txiki", "slow"], { ...plain, args: ["--runtime", "txiki"], script: "smoke:exe:txiki" }),
  bun("update", "scripts/smoke-update.ts", ["package", "slow"], { ...plain, script: "smoke:update" }),
  // @tarve/update-ui: built v1.0.0 offers v1.0.1 in its update window, installs it and relaunches into it.
  bun("update-ui", "scripts/smoke-update-ui.ts", ["package", "update-ui", "slow"], { ...plain, script: "smoke:update-ui" }),
  bun("update-ui-runtimes", "scripts/smoke-update-ui-runtimes.ts", ["runtime", "update-ui", "node", "txiki", "slow"], { setup: ["build:wasm"], script: "smoke:update-ui-runtimes" }),
  bun("pack", "scripts/smoke-pack.ts", ["package", "slow"], { ...plain, script: "smoke:pack" }),
  bun("package", "scripts/smoke-package.ts", ["package", "slow"], { ...plain, script: "smoke:package" }),
  bun("node-package", "scripts/smoke-node-package.ts", ["package", "node", "slow"], plain),
  bun("node-cli-package", "scripts/smoke-node-cli-package.ts", ["package", "node", "slow"], { ...plain, script: "smoke:node-cli-package" }),
  // Manual: needs a person in front of the machine
  bun("device-real", "scripts/smoke-device-real.tsx", ["device", "manual"]),
  // A real microphone (or Stereo Mix, a virtual cable, WSLg's RDP source): latency and CPU.
  bun("audio-capture-device", "plugins/audio-capture/scripts/device-smoke.tsx", ["plugins", "audio", "device", "manual"], { setup: ["build:audio-capture"], script: "smoke:audio-capture-device" }),
  // A virtual controller: ViGEmBus on Windows, a writable /dev/uinput on Linux (neither installed by it).
  bun("gamepad", "plugins/gamepad/smoke/smoke.ts", ["plugin", "gamepad", "runtime", "node", "txiki", "manual"], { platforms: ["win32", "linux"], script: "smoke:gamepad" }),
  // Android (an emulator or device on adb; same steps as .github/workflows/android.yml)
  bun("android-native", "scripts/build-android.ts", ["android", "slow"], { ...plain, args: ["--abi", "x86_64"] }),
  bun("android-ci-build", "packages/core/cli.ts", ["android", "slow"], {
    ...plain, args: ["build", "scripts/smoke-android-ci.tsx", "--target", "android-x64", "--name", "CiSmoke", "--app-id", "dev.tarve.cismoke", "--outfile", "dist/CiSmoke.apk"],
  }),
  { name: "android-ci", command: ["bash", "scripts/android-ci-smoke.sh"], tags: ["android", "slow"], needsNative: false, needsExamples: false },
  bun("android-apis", "packages/core/cli.ts", ["android", "manual"], {
    ...plain, args: ["build", "scripts/smoke-android-apis.tsx", "--target", "android-x64", "--name", "ApiSmoke", "--app-id", "dev.tarve.apismoke", "--protocol", "myapp", "--outfile", "dist/ApiSmoke.apk"],
  }),
  bun("android-bun", "packages/core/cli.ts", ["android", "manual"], {
    ...plain, args: ["build", "scripts/android-bun-smoke.tsx", "--target", "android-x64", "--runtime", "bun", "--permission", "CAMERA"],
  }),
  bun("android-features", "scripts/android-features-smoke.ts", ["android", "manual"], { ...plain, script: "smoke:android-features" }),
  // Needs native/android/<abi>/libtarve_native.so (bun run build:native:android).
  bun("audio-capture-android", "plugins/audio-capture/scripts/android-smoke.ts", ["android", "plugins", "audio"], { ...plain, script: "smoke:audio-capture-android" }),
  bun("maps-android", "plugins/maps/scripts/android-bench.ts", ["android", "plugins", "manual"], { ...plain, script: "bench:maps:android" }),
  // Expects work/gamepad-smoke/GamepadSmoke.apk (built as plugins/gamepad/smoke/android.ts says).
  bun("gamepad-android", "plugins/gamepad/smoke/android.ts", ["android", "plugin", "gamepad", "manual"], plain),
  // An emulator's virtual sensors, set from its console, through @tarve/plugin-sensors.
  bun("plugin-sensors-android", "plugins/sensors/scripts/android-smoke.ts", ["android", "plugins", "slow"], { ...plain, script: "smoke:plugin-sensors:android" }),
  // @tarve/plugin-lottie: an app that played an animation closes without a crash.
  bun("plugin-lottie-android", "plugins/lottie/scripts/android-smoke.ts", ["android", "plugins", "slow"], { ...plain, script: "smoke:plugin:lottie:android" }),
  // @tarve/plugin-push: simulated FCM deliveries (foreground, background, taps, a closed app) through its debug receiver.
  bun("android-push", "plugins/push/scripts/android-smoke.ts", ["android", "plugins", "slow"], { ...plain, script: "smoke:android-push" }),
  bun("android-background-tasks", "plugins/background-tasks/scripts/android-smoke.ts", ["android", "plugins", "slow"], { ...plain, script: "smoke:background-tasks:android" }),
];
