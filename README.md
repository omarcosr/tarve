# Tarve

Native desktop UI for **Bun + TypeScript/TSX**.

Tarve turns a TSX tree into a retained native interface. It does not use a browser, DOM, or React runtime. Layout is handled by **Taffy**, text shaping and editing by **Parley**, and rendering is selectable between GPU and low-memory CPU paths.

> **Current supported targets:** Windows x64, Linux x64 and Android (arm64, x86_64)
>
> **Runtimes:** Bun 1.4+, Node.js 26.10+, txiki.js / QuickJS-ng, Go and Rust (see [Runtimes](#runtimes))
>
> **Package:** [`@tarve/core`](https://www.npmjs.com/package/@tarve/core) (CLI: `tarve`)
>
> **License:** Apache-2.0

## Highlights

- Native TSX UI with a dedicated `@tarve/core` JSX runtime.
- Retained Taffy Flexbox/Grid layout with incremental property and structural updates.
- Parley text shaping, selection, clipboard (text, files, images), IME composition, native undo/redo, and Unicode-aware editing.
- Native Windows D3D11/DXGI renderer with Vello/WGPU fallback; Linux uses Vello/WGPU. Both platforms provide a `vello_cpu + softbuffer` CPU renderer.
- shadcn-inspired components and semantic light/dark theme tokens.
- Native Markdown, syntax-highlighted Code, and Diff leaves designed for large documents.
- 3D scenes in the layout: `<scene>` with meshes, glTF/GLB models with animations, GPU instancing, orbit cameras and picking, rendered by an embedded Bevy and composited into the frame.
- The standard Canvas 2D API on a bitmap, the same pixels on every renderer, with `OffscreenCanvas`, `ImageBitmap` and `createImageBitmap`, checked against Chromium's canvas.
- Fixed-height, measured variable-height, and externally windowed `VirtualList` modes.
- Accessibility through AccessKit: UI Automation on Windows, AT-SPI on Linux and TalkBack on Android; the system text size and reduced-motion setting apply natively.
- App keyboard shortcuts (`app.registerHotkey`, while a Tarve window has focus), system-wide hotkeys (`app.registerGlobalHotkey`: Windows, Linux X11, and Wayland through the desktop portal), native file dialogs, custom title bars, window positioning, and standalone Windows/Linux builds.
- Event-driven Bun/native bridge with no continuous idle polling: an idle window presents zero frames.
- Development mode with in-window runtime error overlay, same-window remount under `bun --hot`, and a native frame-time graph.

## Installation

For a published package:

```powershell
bun add @tarve/core
bun add -d typescript @types/bun
```

Use this TypeScript configuration:

```json
{
  "compilerOptions": {
    "target": "ESNext",
    "module": "ESNext",
    "moduleResolution": "Bundler",
    "strict": true,
    "noEmit": true,
    "jsx": "react-jsx",
    "jsxImportSource": "@tarve/core",
    "types": ["bun", "@tarve/core/assets"]
  }
}
```

## Quick start

```tsx
import { Button, Column, Text, Window, createApp } from "@tarve/core";

let count = 0;

function App() {
  return (
    <Window title="Counter" width={520} height={360}>
      <Column flex={1} align="center" justify="center" gap={16}>
        <Text size={42} weight={700}>{count}</Text>
        <Button onClick={() => count++}>Increase</Button>
      </Column>
    </Window>
  );
}

const app = createApp(App);
await app.ready;
await app.closed;
```

State can be plain variables: the app renders the view again after every event handler, hotkey or menu item that ran. An app that keeps its state in `store()`s and signals can drop that render with `createApp(App, { renderAfterHandlers: false })`: a hover or click whose handler changed nothing then costs no render, and renders come from store writes, `app.update()` and `rerender()` (see `packages/core/SKILL.md`). `@tarve/ui-extra`'s command components (`EditableText`, `FindBar`, `GridView`, `ShortcutRecorder`, `SplitButton`, `Toolbar`) keep their uncontrolled state in plain variables: control their values, or leave the option on.

Run it with the `tarve` CLI, under Bun or Node.js 26.10+ — the same commands work with either:

```powershell
bunx tarve run app.tsx      # Bun
npx tarve run app.tsx       # Node.js
bunx tarve dev app.tsx      # hot reload into the same window (npx tarve dev on Node)
bunx tarve snapshot app.tsx # run, save the first settled frame as app.png, close
```

`tarve` uses the runtime that launched it: `bunx`/`bun run` pick Bun, `npx`/`npm run` pick Node (Bun, as before, when Node is older than 26.10). `--runtime bun|node` overrides it. With Bun you can still run the source directly with `bun app.tsx`. What follows `--` goes to the app (its `process.argv`), not to `tarve`: `bunx tarve run app.tsx -- --verbose`.

## New packages

| Package | What |
| --- | --- |
| `create-tarve` | `bun create tarve my-app` / `npm create tarve my-app` — templates `basic`, `tailwind`, `svelte`, `tray`, `rust` |
| `@tarve/router` | Stack and tab navigation with typed params (`route("/users/:id", …)`), `<RouterView>`, `<TabBar>`, `<Link to>`; async guards, back/forward history, keep-alive screens, nested layouts with `<Outlet>` |
| `@tarve/transitions` | Shared-element transitions (`<SharedElement id>` morphs between views, list → detail), `<ContentTransition>` cross-fade/slide/scale between keyed children, and a `@tarve/router` adapter |
| `@tarve/documents` | Document-based apps: dirty state that follows undo, open/save/save as/revert/close, atomic autosave (recovery file or in place), crash recovery, recent files (and the Windows jump list), the standard File menu, a window per document and "save changes?" on close and quit |
| `@tarve/ui-extra` | Extra widgets on the public components. Inputs: `RangeSlider`, `NumberInput`/`Stepper`, `TokenField`, `Autocomplete`, `ColorPicker`, `DateRangePicker`, `TimeInput` — controlled or not, accessible, RTL, locale-aware. Commands: `Toolbar` (overflow menu, roving focus), `SplitButton`, `EditableText`, `GridView` (virtualized, 100k items, multi-select and drag-select), `FindBar` with a host search interface, `ShortcutRecorder` |
| `@tarve/test` | Testing Library–style `render`, queries, `fireEvent`, `waitFor` and PNG snapshots over `@tarve/headless`; a fake clock (`installClock`: timers, frames, motion), pointer/touch/key-chord/IME/clipboard input, per-test environment (dark mode, reduced motion, locale, RTL, size, DPI, platform) and accessibility tree queries |
| `@tarve/plugin-audio-capture` | Official plugin ([plugins/audio-capture](plugins/audio-capture)): microphone input devices with hot-plug, PCM frames with back-pressure, a native peak/RMS meter and WAV recording (WASAPI, PulseAudio/PipeWire, AAudio) |
| `@tarve/plugin-video-render` | Official plugin: `renderVideo("title.tsx", { output: "a.mp4", fps, duration })` renders a video program's view offscreen, its timers and `Date` on the video's clock, to MP4 (H.264) or WebM, with Media Foundation, GStreamer or an opt-in ffmpeg ([README](plugins/video-render)) |
| `@tarve/plugin-terminal` | Terminal emulator plugin: `<Terminal session>` on a canvas, alacritty_terminal's screen model, programs on ConPTY or a Unix pseudo terminal (Windows, Linux, Android); see [plugins/terminal](plugins/terminal) |
| `@tarve/plugin-maps` | Official plugin ([plugins/maps](plugins/maps)): `<MapView>` slippy maps over the app's tile source — drag, fling, wheel, pinch and keyboard, markers, shapes, `fitBounds`, disk-cached tiles |
| `@tarve/plugin-gamepad` | Game controllers (plugin): connect events, W3C standard-layout snapshots, deadzones, rumble, opt-in D-pad focus navigation — [plugins/gamepad](plugins/gamepad/README.md) |
| `@tarve/plugin-lottie` | `<Lottie>`: Lottie animations (Bodymovin JSON and `.lottie`) with play/pause/stop/seek, loops, speed, direction, segments and markers, slot overrides, drawn natively into a surface at the animation's frame rate (Windows, Linux, Android) |
| `@tarve/plugin-camera` | Cameras (plugin): list, live preview drawn natively into `<surface>`, JPEG/PNG photos upright through EXIF, H.264 MP4 recording on Windows and Android; Media Foundation, PipeWire portal/V4L2, Camera2 ([README](plugins/camera/README.md)) |
| `@tarve/plugin-sensors` | Official plugin ([plugins/sensors](plugins/sensors)): accelerometer, gyroscope, magnetometer, light, orientation (quaternion and Euler), proximity, step counter, compass and screen orientation on Android, Windows and Linux; per-sensor availability, a rate per subscription, timestamped readings in batches |
| `@tarve/plugin-purchases` | In-app purchases: Google Play Billing on Android, the Microsoft Store for MSIX apps on Windows; products, purchases, pending purchases, restore, entitlements and what a server needs to verify them ([plugins/purchases](plugins/purchases)) |
| `@tarve/plugin-push` | Remote push notifications: FCM on Android, WNS for packaged Windows apps; tokens, foreground/background messages, taps ([plugins/push](plugins/push/README.md)) |
| `@tarve/update-ui` | Sparkle-style updates over the update API: "Check for Updates…", scheduled checks with a user setting, a window with version, size and release notes, Install / Skip / Remind Me Later, progress, relaunch now or on quit, "updated to X" / "rolled back to Y" |
| `@tarve/plugin-background-tasks` | Handlers the OS runs with no window while the app is in the background or closed: one-off and periodic tasks with network/charging/idle constraints, a time budget and retries (JobScheduler, Task Scheduler, systemd user timers) |

App-level additions: `app.onOpenUrl` / `app.onOpenFiles` with `protocols` / `fileTypes` (deep links and file associations), `app.share`, `app.getCurrentPosition` and `app.authenticate` (Android and Windows), `app.recognizeSpeech` (Android dictation with partial results and the microphone level; `{ supported: false }` on desktops for now), `app.secureStore` (secrets sealed with Android Keystore or Windows DPAPI, or kept in the Linux keyring through the Secret Service: GNOME Keyring, KWallet, KeePassXC; `{ supported: false }` on macOS and on a Linux session without one), `app.keepAlive` (an Android foreground service while held; `{ supported: false }` on desktops), `app.moveToBackground` (Android sends the task behind the launcher; desktops minimize the window), `app.clipboard` HTML, images, files, sensitive writes and `onChange` (Windows and Linux; see [Clipboard](#clipboard)), the Android phone services `app.vibrate`, `app.hapticFeedback`, `app.lockOrientation`/`unlockOrientation`, `app.setSystemBars`, `app.pickMedia`/`readContent`, `app.onShareReceived` and `viewport().safeArea` (see [Android](#android); each answers `{ supported: false }` on Windows, Linux and macOS), `app.lifecycle()` / `app.onLifecycleChange` (`"active"`, `"inactive"` or `"background"` as the Android activity resumes, pauses or stops, from the first render on, which a launch renders `"inactive"`; the listener hears the current state at once; `"active"` on desktops for now), and `definePlugin` (see [Plugins](#plugins)). File services on Windows and Linux (also plain functions exported from `@tarve/core`; `{ supported: false }` on macOS, Android and `@tarve/headless`): `app.showInFolder(path)` opens the file manager with the file selected (Explorer; `org.freedesktop.FileManager1`, else `xdg-open` on the folder), `app.moveToTrash(path)` moves it to the Recycle Bin (undoable from Explorer, no prompt) or the FreeDesktop trash and never deletes for good: on a drive without a Recycle Bin (a network share, a `subst` drive), one turned off or one too small for it (its size limit), the file stays and `error` says "no Recycle Bin for this drive", `app.fileIcon({ path } | { extension, size })` gives a file's or a file type's icon as RGBA for `<Image src={icon}>` (the Shell's icon; the icon theme's for its MIME type), and `app.standardDirectories()` lists home, temp, documents, downloads, desktop, pictures, music and videos (KNOWNFOLDERID; xdg-user-dirs, where `desktop` is `~/Desktop` when unset and the others are left out), the settings, data and cache bases and the app's own `appConfig`, `appData` and `appCache` under them (named by `createApp`'s `appIdentity.id`, else package.json `tarve.appId`, as `appConfigDirectory()` and Tarve's own window state, `secureStore` and crash logs are, which move there from the package's folder; the app moves its own files from `appConfigDirectory(<tarve.appId or package name>)` itself, and that folder stays). Absolute paths may be written either way (`C:/a/../b.txt`, `\\?\C:\b.txt`); `/x` names no drive on Windows and is refused. For tests and CI, `TARVE_DEVICE=fake` in the app's environment makes the native library answer the device services deterministically (no share UI, location source or biometric prompt; same on Bun, Node and txiki; details in `packages/core/src/device.ts`).

System state (Windows and Linux; on macOS every call answers `{ supported: false, error }`, never a made-up value): `app.setStartAtLogin(enabled, { args })` / `app.startAtLogin()` (the Run value the Windows setup writes, a packaged app's StartupTask when package.json sets `tarve.startAtLogin`, a Linux XDG autostart entry that keeps the installed desktop entry's name and icon, updates only its own keys in an entry the user changed, and hides a system-wide entry of the same name when turned off), `app.keepAwake({ display })` (holds released with `release()` or the window; Windows execution state; on Linux a logind block inhibitor and what the desktop honours: GNOME's session manager for suspend and idle (MATE, Cinnamon and Budgie share it), `org.freedesktop.PowerManagement` on KDE Plasma and Xfce, `org.freedesktop.ScreenSaver` for the display elsewhere, and on other desktops logind alone, which a desktop suspending as the user honours only from systemd 257 on; `supported: false` when nothing could hold the system; on Windows Modern Standby devices only a `display` hold reliably keeps the system out of standby once the display would turn off), `app.onPowerChange` (AC or battery, `event: "suspend" | "resume"`; on Linux a logind delay inhibitor holds the suspend until the app took the event, at most 2 s, as Windows allows), `app.onBatteryChange` (level, charging, time to full or empty; on Windows called when the power source or the percentage changes, the only battery changes Windows tells of), `app.onNetworkChange` (online, metered), `app.onMemoryPressure` (low memory, Windows memory resource notifications or Linux PSI), `app.onLocaleChange` (languages, region, date/time/number/currency formats, first day of the week, 12/24 h, with the user's own changes) and `app.onScreensChange` (monitors added or removed, resolution, scale; RandR on X11, the compositor's outputs on Wayland). Each `on…` listener gets the state at once, then each change; a topic nobody listens to has no OS watch, thread or timer. `app.powerState()`, `app.battery()`, `app.network()` and `app.locale()` read once. `Intl` keeps each runtime's own default locale (the OS locale on Windows; Node's and Tarve's txiki.js `Intl` take `LC_ALL`/`LC_MESSAGES`/`LANG` on Linux, where Bun's stays `en-US`): no runtime lets an app replace it, so pass `app.locale()`'s `formatLocale` and `hour12` where the user's own formats matter.

## Build a standalone executable

The package CLI compiles a Tarve application into a standalone executable and embeds the native runtime. Windows produces a `.exe`; Linux produces an ELF executable with no required extension. The target defaults to the current host. Published Tarve packages contain both Windows x64 and Linux x64 native runtimes, so `--target` can switch between those targets without rebuilding Tarve's Rust runtime.

```powershell
bunx tarve build app.tsx --outfile dist/App.exe   # Bun executable
npx tarve build app.tsx --outfile dist/App.exe    # Node.js executable
```

```bash
bunx tarve build app.tsx --outfile dist/App
```

Cross-compile explicitly from either Windows x64 or Linux x64:

```bash
bunx tarve build app.tsx --target windows-x64 --outfile dist/App.exe
npx tarve build app.tsx --target linux-x64 --outfile dist/App
```

The published package already contains both runtimes, so `tarve build` needs no Rust toolchain. Both runtimes produce a GUI executable (no console window on Windows) named and versioned after the app (`--name`, `--version`).

`tarve build` links only the native subsystems the app's code can reach (`--native-features auto`, the default): `vello-gpu`, `syntax`, `markdown`, `net`, `media`, `scene3d`, `images` (every image decoder and encoder) and `svg` (the SVG renderer). An app that shows no image and no SVG (no `Image`, `<img>`, `Avatar`, `Svg`, `Icon` or a component drawing one, such as `TitleBar` or `Select`, no CSS `url(…)`, canvas images or images on the clipboard, in pastes or drops) leaves `images` and `svg` out; PNG and ICO window, tray and taskbar icons still decode. In doubt (an element type or module chosen at run time) both stay in. From a Tarve checkout with Cargo it compiles the exact set; from npm it takes the smallest prebuilt variant covering it, all of which carry `images` and `svg`. `--native-features all|core|<list>` (or `TARVE_NATIVE_FEATURES`, package.json `tarve.nativeFeatures`) overrides it; every explicit list, `core` included, keeps `images` and `svg`, so only `auto` leaves them out. An image or SVG asked of a library auto built without its feature fails with an error saying to build with `--native-features all` or any explicit list.

**Trimmed Bun executables.** When the running Bun supports `--trim`, a Bun build leaves Bun's command line out of the executable (`bun install`, `bun test`, `bun build`, the package manager: `examples/counter` goes from 174.6 to 105.0 MB on Windows). Every Bun and Node.js API stays. `--no-trim` (`trim: false`) keeps the whole runtime. A trimmed executable started as `bun` (`BUN_BE_BUN=1`) always ends with exit code 70. `Bun.build()` in it ends the process the same way whenever a `package.json`, `tsconfig.json` or `jsconfig.json` is in the working directory, the directory of an entry point or a parent of either, so building a project's files fails; with `BUN_INSPECT` set it ends once the inspector starts if one of them is in the working directory or a parent of it. Away from all of them both work. So when the app's code may call `Bun.build()` (any use of the `Bun` global or the `"bun"` module that may reach `build`) or names `BUN_BE_BUN`, the build keeps the whole runtime and prints why; `--trim` (`trim: true`) trims it anyway. App packs installed later (`--packs`) are not part of that check: if a later pack may call `Bun.build()`, build its host with `--no-trim`. With `--aot`, trimming happens only with `--trim`, because it then also removes the APIs the compiler sees no use of, including those a pack or `eval`'d code would call.

The build API is also exported:

```ts
import { build } from "@tarve/core/build";

await build({
  entrypoint: "app.tsx",
  target: "linux-x64",
  outfile: "dist/App",
  name: "My App"
});
```

### Installers and portable archives

`tarve package` wraps a built executable (or builds `app.tsx` first, one build per target OS) into distributable packages, written in pure TypeScript with no external tools:

```bash
bunx tarve package dist/App --format deb,tar --version 1.2.0 --categories "Utility;Office"
bunx tarve package app.tsx --format zip,msix --version 1.2.0 --publisher "Acme Inc." --out dist/packages
```

| Format | Output |
| --- | --- |
| `deb` | `<app>_<version>_amd64.deb`: `/opt/<app>/<exe>`, `/usr/bin/<app>` symlink, `.desktop` entry and hicolor icon |
| `rpm` | `<app>-<version>-1.x86_64.rpm` (Fedora, RHEL, openSUSE): `/usr/lib/<app>/<exe>`, `/usr/bin/<app>` symlink, `.desktop` entry, hicolor icon and MIME types; a v4 RPM written in TypeScript (no `rpmbuild`), checked with `rpm -qip`, `rpmkeys -K` and `rpmlint` |
| `tar` | `<app>-<version>-linux-x64.tar.gz`: executable, `.desktop`, icon and `install.sh` (per-user install into `~/.local`) |
| `zip` | `<App>-<version>-windows-x64.zip`: portable folder with the `.exe` |
| `msix` | MSIX folder with `AppxManifest.xml` and logos; packed into a `.msix` when `makeappx` (Windows SDK, `TARVE_MAKEAPPX`) is found, signed when Windows signing is configured (below) |

A Go executable (built against `go/tarve`) does not embed the native runtime, so every format puts it beside the executable (`tarve_native.dll`, `libtarve_native.so`), where the Go host loads it: the runtime `tarve build` would embed for that target.

Name, version, icon, description and publisher come from the same `package.json` `"tarve"` metadata as `tarve build` (flags override them). AppImage is not produced (it needs the AppImage runtime and squashfs); use `tar`. The API is `packageApp({ executable, format })` from `@tarve/core/package`.

**Linux dependencies.** The `.deb` declares `Depends` and the `.rpm` `Requires` from `package.json` (plus `--depends` / `--requires`, repeatable); a Tarve executable needs nothing beyond what a desktop has, so both are empty unless the app adds its own (a media player calling `libmpv`, for instance):

```json
{ "tarve": { "linux": { "depends": ["libmpv2 | libmpv1", "libc6 (>= 2.31)"], "requires": ["mpv-libs", "glibc >= 2.31"] } } }
```

Each entry is one relation as `dpkg` writes it (`name`, `name:arch`, `name (op version)` with `<<`, `<=`, `=`, `>=` or `>>` and a version starting with a digit; alternatives joined by `|`) or one RPM capability (`name`, `name >= [epoch:]version[-release]`, a file path or `libasound.so.2()(64bit)`); anything else, such as two relations in one string, is refused.

The `.rpm` also takes `license` and `homepage` from `package.json`. It is not GPG-signed: `dnf install ./app.rpm` installs it with a warning, while `rpm -i` on Fedora 45 and later refuses unsigned packages unless you sign it (`rpmsign --addsign`) or pass `--nosignature`.

**Windows code signing.** With a certificate configured, `tarve package` signs (Authenticode, SHA-256) a copy of the Windows executable and a Go app's runtime before packing them, the `.msix` once `makeappx` packed it, and the `setup` installer after the app is embedded in it; the built executable is left as it was, and a failed signing (a timestamp server down, say) leaves nothing under the output name. `tarve release` signs its Windows artifacts the same way unless `--sign` gives it a command. The password is read from the environment variable the configuration names and is never stored, printed, written to disk or put on a command line (where other users and process auditing would see it): `osslsigncode` (Linux, or `TARVE_SIGNTOOL`) reads it from stdin, and with `signtool` (Windows SDK, the default on Windows), which takes a password only as an argument and a key only from a persisted key container, Windows PowerShell reads it from stdin and passes it to .NET alone (to no cmdlet, so PowerShell module logging does not record it), opens the `.pfx` with an in-memory key, copies that key into a container of the user's Microsoft Software Key Storage Provider named `tarve-sign-<PowerShell pid>-<its start time>`, and signtool signs with that container (`/csp … /kc …`), which is deleted when signing ends; nothing goes into a certificate store. A signing run killed before it ends (a CI job cancelled while signtool waits on the timestamp server, say) leaves its container, the certificate's private key protected only by that Windows account (any process running as the account can use it), in `%APPDATA%\Microsoft\Crypto\Keys`, and the public certificate as `tarve-sign-….cer` in the temporary folder, until the next signing run by the same account, which first deletes every `tarve-sign-` container and `.cer` whose PowerShell process is gone (never another program's; one it cannot delete then, such as one another run is deleting, does not fail it and is left to a later run). A run's own `.cer` that a scanner still holds when signing ends is left the same way (its container is deleted first). On a machine that keeps the profile after a killed run, sign again or delete the container yourself (`certutil -user -csp "Microsoft Software Key Storage Provider" -delkey tarve-sign-…`). `tarve.windows.sign` has no certificate store or thumbprint option; to sign with a certificate kept in a store or on a token, `tarve release --sign` takes your own command (`signtool sign /sha1 <thumbprint> … {file}`), and `tarve package` has no such option. That step needs PowerShell in FullLanguage mode (not under a Constrained Language policy) and .NET Framework 4.7.2 or later (Windows 10 1803 and Windows Server 2019 on). The installed `Uninstall.exe` is the installer without the app it carries, so it is not signed:

```json
{ "tarve": { "windows": { "sign": { "certificate": "certs/app.pfx", "passwordEnv": "CODESIGN_PASSWORD", "timestampUrl": "http://timestamp.digicert.com" } } } }
```

```bash
CODESIGN_PASSWORD=… bunx tarve package app.tsx --format zip,setup --version 1.2.0
bunx tarve package dist/App.exe --format msix --certificate app.pfx --password-env CODESIGN_PASSWORD   # flags override the file
```

A `password` field is refused: keep it out of `package.json`. An MSIX certificate's subject must be exactly the package's `CN=<publisher>`. txiki.js executables cannot carry a signature (their bytecode trailer must end the file), so signing one fails with that reason; sign Bun or Node.js builds. macOS apps are signed by `tarve release --sign` on a Mac.

### tarve doctor

`tarve doctor [app.tsx]` checks what this machine and project need and prints how to fix each problem: the host platform (macOS is reported as an unsupported target), Bun, Node.js, txiki.js, Go and Rust versions, the native library `tarve run` would load (present, same protocol as the JS, its shared libraries resolve on Linux, a Wayland or X11 display), the runtimes for cross-building, WebView (none needed: Tarve draws natively; only `app.webSignIn` on Android opens the system WebView), the Android SDK, build-tools, platform, NDK, JDK, the Android runtimes (`@tarve/android-runtime`) and `TARVE_ANDROID_KEYSTORE`, the project's `package.json` `tarve` fields, plugins, `tsconfig.json` JSX settings and `@tarve/*` versions, Windows signing (certificate, password variable set, signing tool) and the update key (valid, ignored by git). `--target windows-x64,linux-x64,android` names what this machine builds (default: the host's own target): what those targets need is an error when it is missing, what only other targets need (Android tools on a desktop-only job, Windows signing on a Linux-only one) and a missing display (build and package need none) are information. It exits with 0 when nothing is wrong, 2 with warnings and 3 with errors, so CI can gate on it; 1 means doctor itself failed (a bad argument), as for every `tarve` command.

## Auto-updates

Built apps can update themselves from signed releases hosted on any HTTPS server (GitHub Releases, S3/R2, a CDN). The full guide is at [tarve.dev/docs/updates](https://tarve.dev/docs/updates).

```bash
bunx tarve keygen                                   # once: ./tarve-update.key (secret) + the public key
bunx tarve build app.tsx --version 1.2.0 --outfile dist/App.exe
bunx tarve release --version 1.2.0 --artifact win32-x64=dist/App.exe --out dist/updates \
  --sign "signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /a {file}"   # optional Authenticode
# upload dist/updates: the executables first, latest.json last
```

```ts
import { canInstallUpdate, checkForUpdate, downloadUpdate, installUpdate } from "@tarve/core";

const update = await checkForUpdate({ url: "https://example.com/app/latest.json", publicKey: "…" });
if (update && canInstallUpdate()) installUpdate(await downloadUpdate(update, { onProgress: (n, total) => {} }));
```

`latest.json` is signed with Ed25519 and lists the size and SHA-256 of each platform's executable; the app checks the signature, only accepts newer versions, HTTPS URLs and a matching app name, and verifies the download before `installUpdate` swaps the executable and restarts. Windows executables are signed before they are hashed: with `package.json` `tarve.windows.sign` (or `--certificate`), as `tarve package` signs, or with `--sign` (or `TARVE_SIGN_COMMAND`), which runs your own Authenticode command instead. Self-updating needs a writable install folder (per-user or portable); `canInstallUpdate()` is false under `Program Files` or a package manager. Works the same in Bun, Node.js and txiki.js builds, including app packs.

**Delta updates.** `--delta-from platform=path` (repeatable) gives `tarve release` the earlier builds your users run; for each it writes a binary diff to the new executable (`<App>-<version>-<platform>-from-<hash>.delta`) and lists it under the artifact with the SHA-256 of the build it starts from. `downloadUpdate` takes the diff for the installed executable when there is one, rebuilds the new executable from it beside the old and checks the result against the release's SHA-256; a missing, corrupted or mismatched diff falls back to downloading the whole executable (`delta: false` always does). The diff is applied a chunk at a time (asynchronously, so the app's thread keeps running, with memory near a few chunks) and may build nothing larger than the release's signed size. An app-only release shares the JS runtime and the native library with the previous build, so its diff is a small fraction of the executable. Not for `darwin-*`: macOS updates replace the whole `.app`.

```bash
bunx tarve release --version 1.2.1 --artifact win32-x64=dist/App.exe --delta-from win32-x64=releases/1.2.0/App.exe --out dist/updates
```

**Rollback.** `installUpdate(file, { rollback: true })` (or `{ rollback: { timeoutMs } }`, 30 s by default) keeps the running version as `<exe>.old` and starts the new one through a small watchdog (PowerShell on Windows, `/bin/sh` on Linux). The new version calls `confirmUpdate()` once it works; if it exits with an error first, cannot start at all, or does not confirm in time, the watchdog stops it together with every process it started (a job object on Windows; on Linux a transient scope of the user's systemd, `systemd-run --user --scope`, or, where no user systemd runs, the app's process group, which misses a process the app starts in a session of its own, such as with `setsid` or Node's `detached`, unless it runs the app's executable), ends every other process of the same user still running the failed build (on Windows those that started before the restore began; a later start hands itself to the watchdog), puts the previous executable back, starts it, and records the failed build in `<exe>.update-bad` (one SHA-256 per line, every build rolled back) so `checkForUpdate` does not offer it again on that machine. A process of another user, or one the watchdog may not open, it neither sees nor ends. Should putting the previous executable back fail (on Windows while such a process still runs the failed build or a program holds the file open without letting it be deleted, as some scanners do; on Linux, where a running process cannot keep it out, only when the rename itself fails: permissions, a read-only or failing disk), the watchdog keeps its lock and heartbeat and tries again (every 100 ms on Windows, ending the failed build's processes again every 10 s; every second on Linux) for as long as it takes, starts of the app meanwhile hand their launches to it, and all of them start once the previous build is back; should the watchdog itself be stopped meanwhile, the record stays and the next start resumes the restore. Only the process the watchdog started on trial can confirm: a built executable takes `TARVE_UPDATE_TRIAL` out of its environment at startup, so its children cannot, and `confirmUpdate()` in any other start returns `false` and leaves the trial alone, so it is safe to call on every start. While a trial is pending (`<exe>.update-trial`), `installUpdate` in another instance throws and `cleanupUpdate` keeps `<exe>.old`; a plain `installUpdate` and `cleanupUpdate` hold the same record while they swap or remove files, so none of them removes the `<exe>.old` of an install running at the same moment. One watchdog supervises a trial: it holds `<exe>.update-lock` exclusively for its whole life (a handle opened without sharing on Windows, `flock` on Linux; the file stays), and a start checks it with a shared handle or `flock -s`, so two checks never keep each other out. A second watchdog hands its launch to it instead of running, and so does every start of the app while it runs, so the build on trial runs nowhere outside its job or scope (what the app on trial starts inherits `TARVE_UPDATE_WATCHED` and carries on inside it); once the trial is decided, the watchdog starts each launch handed to it (`<exe>.update-launch-<pid>-<random>`) with that launch's arguments and working directory, so a second click or a file opened during the trial opens the kept build a moment later. A handed launch is not the start it replaces: that start exits with 0 at once (a caller waiting for its output or exit code gets neither), and the watchdog starts the app later with the watchdog's own environment (that of the process that installed the update or resumed the trial), without a console or standard input and output, not elevated even when the start was, and nobody receives its exit code. Once the trial is decided the watchdog closes: it removes its heartbeat first (a start from then on runs by itself), starts its own launch and every launch handed to it, including one a watchdog cut short had already taken, removes the trial's files and the record last, and lets go of the lock when it exits. A launch handed to a watchdog that is stopped before it starts it stays with the record: the next start launches a new watchdog, which starts it once it decides, or, when the trial cannot be resumed, deletes it with the trial's other files. While an install copies (no hard links on FAT32 or exFAT, or another drive), it rewrites its heartbeat (`<exe>.update-alive`) as it starts and after each flush, flushing every 4 MiB or every 2 s, whichever comes first: the heartbeat is never older than about 2 s plus the time the disk takes to write 4 MiB, so no start takes the install for one cut short on a disk writing at least 0.6 MB/s; on a slower disk a start can, and the update can be lost. Each step is on disk before the next and the executable is replaced by a single rename, so a crash or power cut never leaves the app without a runnable executable; when the watchdog is gone mid-trial (a restart, a killed process), the next start of the app hands the trial back to a new watchdog, which starts the app with that start's arguments and working directory and still rolls back a build that fails. A trial always ends: when no watchdog can start, or the install was cut short before its watchdog script was in place, that start ends the trial, keeps the executable in place and says why on stderr (`Tarve: the update trial of <exe> ended without its watchdog, keeping the build in place: <reason>`), and when the watchdog cannot start at install time, `installUpdate` undoes the update and throws. Only an app that uses the update API carries that check: `tarve build` puts it first in the bundle only when the bundle holds the update API, and a Go app only when it imports `go/tarve/updates`; an app that does not use the update API carries none of its code (its bundle has the same size and, before identifier minification, the same bytes as without the updater; the minifier picks names from the text of every module `@tarve/core` exports, used or not, so the names can differ). With no trial pending the check itself is one file lookup (`<exe>.update-trial`), but its module imports `node:child_process`, which an app calling `installUpdate` loads anyway and one calling only `checkForUpdate`, `downloadUpdate`, `confirmUpdate` or `cleanupUpdate` loads at startup for the check alone; a Go app that imports `go/tarve/updates` also initialises `net/http`, `crypto/tls` and `os/exec` with it (package initialisation took 3.3 ms instead of 1.3 ms, mean of 60 starts on Windows). Rollback is supported on Windows and Linux; on Linux the watchdog needs `flock` and `setsid` (util-linux, else `installUpdate` with `rollback` throws); on Windows it needs PowerShell in Full Language mode, so where an application control policy enforces Constrained Language mode `installUpdate` with `rollback` throws (install without it). On macOS `installUpdate` with `rollback` throws (bundles are swapped whole), and app packs always roll back on their own.

```ts
confirmUpdate();   // early in a healthy start: after the first window is up, say
const update = await checkForUpdate({ url, publicKey });
if (update && canInstallUpdate()) installUpdate(await downloadUpdate(update), { rollback: { timeoutMs: 20_000 } });
```

Go apps have the same API in the package `go/tarve/updates` (`CheckForUpdate`, `DownloadUpdate`, `InstallUpdate` with `Rollback`, `ConfirmUpdate`), reading the same `latest.json` and deltas and writing the same trial files and watchdog script; a Go app that does not import it links none of it.

For the whole user-facing flow (a "Check for Updates…" menu item, scheduled checks the user can turn off, the update window, progress, relaunch and the rollback notice), use [`@tarve/update-ui`](packages/update-ui/README.md): `createUpdater({ url, publicKey }).attach(app)`. `runtimeAppMetadata()` (also exported now) gives the name and version `tarve build` baked in.

## Runtimes

Tarve supports five runtimes. Each one keeps its own strengths and limits: there is no promise of feature parity between them, and choosing one means accepting what it offers. The native runtime, components and the app API (`AppHandle`, or `App` in Go) are the same underneath.

| Runtime | Windows x64 | Linux x64 | Android | What it gives you |
| --- | --- | --- | --- | --- |
| **Bun** 1.4+ | `run`, `dev`, `build` | `run`, `dev`, `build` | `build --target android --runtime bun`: the app runs as a Bun executable on the device | the fastest dev loop, `bun:ffi`, `bun:sqlite`, single-file executables; on Android the full Bun API at ~45 MB more download per ABI |
| **Node.js** 26.10+ | `run`, `dev`, `build` | `run`, `dev`, `build` | builds the APK/AAB (the app runs on QuickJS-ng or Bun); Node.js itself publishes no Android build | the npm ecosystem, Node single-executable apps (FFI and SEA are experimental in Node 26) |
| **txiki.js / QuickJS-ng** | `build --runtime txiki` | `build --runtime txiki` | the default engine on the device (`tarve build --target android`), inside the runtime | small executables and APKs (a few MB); a subset of Node's APIs through shims (`fs`, `path`, `os`, `crypto` hashes, `fetch`, `zlib`/gzip sync; on the desktop also `child_process` `spawn`/`spawnSync`, `net` pipes, and plugin FFI through `tjs:ffi`; on Android no child processes or sockets) |
| **Go** | `go run`, `go build` | `go run`, `go build` | `tarve build <go package> --target android`, `tarve dev <go package> --target android` | no JS at all; the Go toolchain and its libraries ([go/README.md](go/README.md)) |
| **Rust** | `cargo run`, `tarve dev\|build\|package <crate>` | `cargo run`, `tarve dev\|build\|package <crate>` | `tarve build <crate> --target android` compiles; not run on a device yet | no JS at all: one executable with the runtime linked in, `view!` markup and signals ([Rust runtime](#rust-runtime)) |

`lockFile(path)` (Go: `tarve.LockFile`) takes an exclusive lock on a file for the process, the same on Bun, Node.js, txiki.js and Android's QuickJS: the native library holds it (the file opened without sharing on Windows, `flock` elsewhere) and the OS lets it go when the process ends, however it ends, so a free lock tells that its last holder is gone. It returns `undefined` (Go: `nil`) while another process, or another lock of this one, holds the file; `release()` lets it go and `remove()` deletes the file while still holding it.

On Android a TSX app runs on QuickJS-ng by default, or on Bun with `--runtime bun` (Bun 1.4 ships Android builds: `bun-linux-arm64-android`, `bun-linux-x64-android`). Node.js has no official Android build, so a Node.js project builds its APK with either engine. txiki.js has no `tarve run`/`dev`; develop on Bun or Node.js and build with `--runtime txiki`. macOS is not a shipped target yet: the npm package ships no macOS runtime, but a source checkout builds one on a Mac (`bun run package:native`). With it, apps open windows on macOS: AppKit runs only on the process main thread, so the window runs there and a JS app in a Worker. Start a Bun or Node.js app with `tarve run` or `tarve dev` (`--runtime node`), not `bun app.tsx`, which fails and says so; `tarve dev` restarts the app when an edit changes a module it imports (no hot reload). `tarve build --target darwin-arm64|darwin-x64` makes a `.app` bundle with Bun, and a plain executable with `--runtime txiki`; `--runtime node` (and `buildNode`) refuse macOS. A Go app calls `CreateApp` and `Run` from the main goroutine, and native answers its requests once `Run` started.

A `--runtime txiki` executable carries Tarve's native library gzipped at libdeflate's strongest level (the win32-x64 core library in 8.1 MB, against 8.6 MB from node:zlib's level 9 on Node.js and 8.3 MB on Bun) and unpacks it as fast at first start. The first build with a given library spends a few seconds on it; every result is checked to decompress to the library (gzip level 9 replaces it if not), cached (`TARVE_CACHE_DIR`, by default `%LOCALAPPDATA%\tarve\cache` or `~/.cache/tarve`) and checked again before later builds reuse it; entries no build used for 30 days are dropped when a new one is written. `TARVE_TXIKI_FAST_GZIP=1` uses gzip level 9 instead, for quick local builds.

## Node.js runtime

The same TSX components, desktop APIs, renderer modes and native bridge run on Node.js 26.10+ with the same `tarve run|dev|build` commands; a Node-only project needs neither Bun nor Rust:

```powershell
npm install @tarve/core
npx tarve dev app.tsx
npx tarve build app.tsx --outfile dist/App.exe
```

`dev` rebuilds TSX and remounts into the same native window when the entry uses `await render(App)`, as with Bun's hot mode. Node builds compile TSX with esbuild and embed the app and native library in a Node.js single-executable application. Node's FFI and single-executable APIs are experimental in Node 26.

The shared build API also accepts `build({ entrypoint: "app.tsx", runtime: "node" })` from `@tarve/core/build`, and Node-only tooling can call `buildNode` from `@tarve/core/build-node`. Cross-compiling works as with Bun: `npx tarve build app.tsx --target linux-x64 --outfile dist/App`. The first build for a target downloads the official Node.js binary of the same version as the Node running the build from nodejs.org (or `NODEJS_ORG_MIRROR`), checks it against the release `SHASUMS256.txt` and caches it (`TARVE_CACHE_DIR`, by default `%LOCALAPPDATA%\tarve\cache` or `~/.cache/tarve`). Offline or with a custom Node build, pass it with `--target-executable path/to/node`; it must be the same Node.js version. As with Bun, the packaged native runtime for that target must match the current protocol.

## Rust runtime

A Rust app is one executable with Tarve's native runtime linked in: no JavaScript and no `package.json`. Its views are `view!` markup written like TSX, with Tarve's elements and components, and its state is signals: a component runs once, and only what reads a signal updates.

```powershell
npm create tarve@latest my-app -- --template rust   # or: bun create tarve my-app --template rust
cd my-app
cargo run
```

```rust
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
#![allow(non_snake_case)]
use tarve::prelude::*;

fn App() -> impl View {
    let count = signal(0);

    view! {
        <Window title="Counter" width={520} height={360}>
            <Column flex={1} align="center" justify="center" gap={16}>
                <Text size={42} weight={700}>{move || count.get()}</Text>
                <Button onClick={move |_| count.update(|n| *n += 1)}>"Increase"</Button>
            </Column>
        </Window>
    }
}

fn main() {
    tarve::run(App);
}
```

`cargo run` needs only Rust 1.88+. The `tarve` command (`npm install -g @tarve/core` or `bun add -g @tarve/core`, or `npx @tarve/core …` / `bunx @tarve/core …` without installing) adds `tarve dev .` (edits of `view!` markup go into the running app, other saves rebuild and restart it), `tarve build .` (one executable in `dist/`, the release profile) and `tarve package . --format zip,setup` (also `deb`, `rpm`, `tar`); the app's name, icon and appId live under `[package.metadata.tarve]` in `Cargo.toml`. Syntax highlighting, Markdown, networking, media, 3D scenes and `tarve::updates` are features of the tarve crate (`syntax`, `markdown`, `net`, `media`, `scene3d`, `updates`), off by default. The crate is not on crates.io: create-tarve takes it from the release's git tag, or from a Tarve checkout with `--tarve-path <dir>`.

**A smaller executable that aborts on a panic (opt-in).** `panic = "abort"` under `[profile.release]` in the app's `Cargo.toml` (the template has the line commented out) leaves the unwinding code out: the counter's Windows executable goes from 15.4 MB to 11.8 MB (−24%). Cargo's own setting is all there is: `tarve build`, `tarve package` (`--format setup` too), `TARVE_NATIVE_PROFILE=release-dev` (the template's inherits the release profile) and `cargo build --release` build with it, and Tarve adds nothing that overrides it. Cargo reads profiles only from the workspace root's `Cargo.toml`: a crate inside a workspace (as `examples/rust-counter`) takes it there, or for one build from `CARGO_PROFILE_RELEASE_PANIC=abort tarve build <crate>`. Debug builds, `tarve dev` (with its hot reload and the `TARVE_DEV` error box) and `cargo test` keep unwinding unless `[profile.dev]` says otherwise (Cargo ignores `panic` for tests). The trade: any panic, on any thread, ends the process at once, without running destructors, so what catches a panic in an unwinding build catches none:

- `<ErrorBoundary>` never shows its fallback: a panic in its children ends the app. The app says so on stderr the first time it builds one (a Windows release build has no console: redirect its stderr to see it).
- `App::on_error`, `AppOptions::on_error` and `AppOptions::dev` hear no panic (from handlers, effects, mounts, `spawn_local` tasks); native's errors and refused commands still reach them.
- The runtime's guards against a panicking dependency: an image or SVG decoder that panics on a corrupt file fails that image in an unwinding build and ends the app with abort; likewise the CPU renderer's raster thread (vello_cpu: the window's graphics are made again), a 3D scene's Bevy engine (`scene3d`: the scene fails and tries again), the syntax and Markdown worker, the file requests (`fileIcon`, `showInFolder`, `moveToTrash`), the clipboard thread, Android's accessibility updates and a 2D canvas's `measureText`. No such panic is known on ordinary input: the panics Tarve met in its dependencies (vello_cpu clips and filters, AccessKit, Bevy's glTF spawner) it avoids before they happen, and 800,000 randomly corrupted PNG, JPEG, ICO, GIF, WebP and SVG files fed to the decoders made none panic. Fonts have no guard of their own but `measureText`'s: a font that made a dependency panic while the window lays out or draws text ends an unwinding app too.
- Also without their guard: an `on_second_instance` listener before the app runs, a relaunch's cleanup, the Windows setup (an unwinding build ends it with exit code 1) and, as `--target android` builds with the same release profile, the JNI entry points. The library the JavaScript and Go hosts load builds with native/Cargo.toml's own profile: its C ABI guards stay.
- The panic message is still printed: Rust's panic hook writes it to stderr before the process aborts, as it does before an unwinding build ends (exit code 101; with abort, 0xC0000409 on Windows and SIGABRT on Linux). Neither shows the error dialog, which is for a window that did not open; an app that wants one, or a log file, installs `std::panic::set_hook` (with `tarve::host::fatal_dialog`), which runs in both.
- Update rollback is the same: the watchdog rolls back a version that panics before `confirm_update`, whether it then exits with 101 or aborts.

Windows x64 and Linux x64 run Rust apps. Android builds (`--target android`) compile but have not run on a device yet; macOS and Windows on arm64 are only type-checked.

## Android

`tarve build --target android` packs an app into a signed APK, or an Android App Bundle for Google Play (arm64-v8a and x86_64; `android-arm64` or `android-x64` for one). It works from Bun and from Node.js, for TSX apps and for Go apps:

```powershell
tarve build app.tsx --target android              # dist/App.apk
tarve build go/examples/counter --target android  # a Go main package
adb install dist/App.apk
tarve build app.tsx --target android --format aab --keystore upload.jks   # dist/App.aab for Google Play
```

The Android runtimes (`<abi>/libtarve_native.so`) ship in `@tarve/android-runtime`, a dependency of `@tarve/core` at the same version, so `npm install @tarve/core` brings them; `TARVE_ANDROID_NATIVE` (a directory with `<abi>/libtarve_native.so`) overrides them. From a source checkout, build them once into `native/android` with `bun run build:native:android` (cargo-ndk and the Android NDK).

**Dev loop on a device.** `tarve dev app.tsx --target android` (or `android-x64` / `android-arm64`) builds a dev APK for the device's ABI, installs it once with adb and launches it. Then it watches the app's package directory: on each save it rebundles only the JS, pushes it with `adb push` to the app's external files directory (`/sdcard/Android/data/<app id>/files/dev/app.js`), and restarts the activity. A dev APK (marked by `assets/tarve/dev`) runs that pushed bundle instead of its own, so nothing is reinstalled. A save shows up on the emulator in about 0.7 s. The app's `console` output and crashes (logcat tag `tarve`, this app only) print in the terminal. A bundling error prints there too, and the app keeps running the last good bundle. Pick the device with `--device <serial>` or `ANDROID_SERIAL` (`adb devices`). Ctrl+C stops watching and leaves the app running. Files the app imports for the first time are pushed beside the bundle. Changes to the manifest, permissions or the icon need a restart of `tarve dev`.

A Go app (`tarve dev go/examples/counter --target android`, a main package directory or a `.go` file) gets the same loop: the dev APK carries its `libtarveapp.so`, and each save of a build input in its module, its Go workspace (`go.work`) or a module it `replace`s with a local directory (watched once created) rebuilds the library for the device's ABI with the NDK. The inputs are what `go list` reports for Android after each reload: the Go and cgo sources and embedded files (`//go:embed`) of its packages, a source new in one of their directories, `go.mod`, `go.sum` and `go.work`; other packages' sources, files build constraints leave out (`_windows.go`, `//go:build ignore`), tests, builds, logs and editor files do not count. When the library changed, it is pushed to `<external files>/dev/libtarveapp.so` (beside it, then renamed over it) and the app's process restarts (a Go runtime loads once per process). The dev APK copies the pushed library into its internal files, read-only (external storage cannot hold code that runs), and loads it instead of its own (`native/src/android/go_dev.rs`); if that copy or load fails, the app stops with the reason in the terminal rather than run its older built-in library. A build error prints in the terminal and the app keeps running the last good build.

```powershell
tarve dev app.tsx --target android --device emulator-5554
```

**Bun on the device.** `--runtime bun` compiles the app with `bun build --compile --target=bun-linux-<arch>-android` (run the build with Bun: `bunx tarve build …`) and packs the executable as `lib/<abi>/libtarvebun.so`, which the package manager extracts (`extractNativeLibs="true"`). The activity starts it as a child process and keeps the window, GPU surface and system services; the app calls the native runtime over a socket pair (`native/src/android/bun_host.rs`, `packages/core/src/bridge/remote.ts`) and wakes on the same event socket as on Linux. The app gets Bun's own APIs (`Bun.file`, `bun:sqlite`, `fetch`, `Worker`, `Bun.spawn` of system binaries such as `/system/bin/toybox`, `Bun.$`) and `process.platform === "android"`; it starts in the app's files directory, its `HOME`. The cost is size: about 45 MB more per ABI in the download (~100 MB installed) against a few MB for QuickJS-ng. `scripts/android-bun-smoke.tsx` checks it on a device.

```powershell
bunx tarve build app.tsx --target android --runtime bun           # dist/App.apk with Bun inside
```

**App Bundle.** `--format aab` (or an `--outfile` ending in `.aab`) links the manifest and resources in protobuf form, lays the module out for bundletool (`manifest/`, `dex/`, `lib/`, `assets/`, `res/`, `resources.pb`), runs `bundletool build-bundle` (native libraries uncompressed and 16 KB aligned in the APKs Play generates) and signs the bundle with `jarsigner` using the same key options as an APK. bundletool comes from `--bundletool path.jar`, `TARVE_BUNDLETOOL`, or a pinned release downloaded once into the Tarve cache (`TARVE_CACHE_DIR`). Google Play rejects bundles signed with the debug key: pass your upload key with `--keystore`. Play also requires a recent `targetSdkVersion` for new apps and updates; Tarve targets API 35 (edge-to-edge: the window background paints behind the system bars and the UI is laid out inside the bars, the display cutout and the keyboard); check Play's current requirement before uploading.

A dev APK is debuggable (`android:debuggable`: `adb shell run-as <app id>`, a debugger, Android Studio's profilers); `tarve build` APKs and bundles never are.

**Permissions.** Every APK declares `INTERNET`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_MEDIA_PLAYBACK`, `POST_NOTIFICATIONS`, `WAKE_LOCK` and `USE_BIOMETRIC` (granted at install, no prompt); `VIBRATE` (also granted at install) only when the app's own code names `vibrate` or `hapticFeedback` (`Vibrate`/`HapticFeedback` in any package of a Go app's module) — list `VIBRATE` in `permissions` when something else vibrates for the app (a plugin, another Go module); without it `vibrate` answers `{ supported: false }` saying so. An app adds its own in package.json (per entry under `tarve.apps["<entry>"].android` too) or with `--permission` (repeatable); a name without a dot is an `android.permission.` one:

```json
{ "tarve": { "android": { "permissions": ["CAMERA", "RECORD_AUDIO", "ACCESS_FINE_LOCATION"] } } }
```

Plugins add theirs, and other manifest entries, from their own `package.json` (see Plugins).

Android blocks plain `http://` by default (media players included). An app that must reach an `http://` server, a media server on the LAN for instance, sets `"cleartextTraffic": true` in the same `tarve.android` object.

Dangerous permissions also need the user's consent at run time:

```ts
const states = await app.requestPermissions(["CAMERA", "RECORD_AUDIO"]); // { CAMERA: "granted", RECORD_AUDIO: "denied" }
const now = await app.checkPermissions(["CAMERA"]);                     // no dialog: "granted", "prompt" (never answered) or "denied"
```

`requestPermissions` shows the system prompt for the ones not granted yet and resolves once the user answers; a permission missing from the manifest is denied at once. Go apps call `app.RequestPermissions("CAMERA")` / `app.CheckPermissions(...)`. On Windows and Linux there is no per-app permission prompt, so both resolve every name as `"granted"`.

**Launcher icon, splash, App Links and share targets.** The same `tarve.android` object configures them:

```json
{ "tarve": { "android": {
  "adaptiveIcon": { "foreground": "icon-fg.png", "background": "#1e293b", "monochrome": "icon-mono.png" },
  "splash": { "background": "#0f172a", "icon": "splash.png" },
  "appLinks": ["https://example.com/items", "https://example.com/users"],
  "shareTargets": ["text/plain", "image/*"]
} } }
```

- `adaptiveIcon`: the launcher icon as Android 8+ draws it, masked to the device's shape: `foreground` and `monochrome` (Android 13 themed icons) are PNG layers of 108 dp whose middle 66 dp is always shown, `background` a PNG or a `#rrggbb` colour. The app's `icon` stays as the bitmap fallback.
- `splash`: the SplashScreen API's background and icon (288 dp, inside a 192 dp circle) from the launch until the app's first frame on Android 12+; before, the background colour alone.
- `appLinks`: `https://host[/path prefix]` links the app opens instead of the browser. Each host gets a verified intent filter (`autoVerify`): publish `https://<host>/.well-known/assetlinks.json` naming the app id and the signing key's SHA-256 fingerprint, or Android asks the user which app opens them. Links arrive through `app.onOpenUrl` (Go: `app.OnOpenUrl`) on launch and while the app runs, like `protocols`. Documents of the app's `fileTypes` that another app opens with it arrive through `app.onOpenFiles` (Go: `app.OnOpenFiles`) as copies in the app's cache of their `content://` streams; a `file://` one is refused (no app hands those out since Android 7, and its path could name the app's own private files).
- `shareTargets`: MIME types the app takes from Android's share sheet (SEND and SEND_MULTIPLE). `app.onShareReceived((content, { initial }) => …)` hears each share, the launch's own included: `content.text` and `subject` (a shared link is text), and `content.files`, the shared images and files copied into the app's cache (only `content://` streams are copied; a `file://` one is dropped, so a share never hands the app a path outside its cache). A share or link that starts the app, a killed one restored from Recents included, has `initial: true`. An app without `shareTargets` ignores shares, even an explicit intent to its activity. Go: `app.OnShareReceived`.

**Phone services.** Each resolves `{ supported, error? }`, and `{ supported: false, error }` on Windows, Linux and macOS, which have none of them for an app to drive:

```ts
await app.vibrate([200, 100, 200]);                 // ms vibrating and pausing in turn (fractions round up); app.vibrate(0) stops
await app.hapticFeedback("confirm");                // HapticFeedbackConstants by name; { performed } says whether it played
await app.lockOrientation("landscape");             // Screen Orientation API lock types; app.unlockOrientation()
await app.setSystemBars({ statusBar: false, navigationBar: false, behavior: "immersiveSticky", icons: "light", edgeToEdge: true });
const { uris } = await app.pickMedia({ media: "image", multiple: true, max: 5 });   // the system photo picker
const bytes = readFileSync(uris[0]);                // node:fs takes content:// URIs on the QuickJS engine only; app.readContent(uri) on every engine
```

`setSystemBars` shows or hides each bar (`default`: a swipe brings them back, a tap reaches the app; `immersiveSticky`: a swipe shows them over the app for a moment), picks their icons (`light`, `dark`, or `auto`, which follows the window's background) and, with `edgeToEdge`, lays the UI out under the bars, the display cutout and the keyboard. `viewport().safeArea` is what they cover (CSS px, each edge's largest), with `viewport().insets.systemBars`, `displayCutout` and `keyboard` apart; a view that reads it renders again when the keyboard or the bars move. Without `edgeToEdge` the layout already keeps clear of them. The bars have no colour of their own: on every Android version they show the app's own pixels under them (black, with light icons, only until the app's first frame), so pick icons that read on what the app draws there — `light` icons over a light app, or `dark` over a dark one, do not. `pickMedia` opens Android's photo picker (`ACTION_PICK_IMAGES`, what PickVisualMedia opens) where the system has it, else the document picker filtered to images and videos, and resolves with the `content://` URIs picked, readable while the app runs (the grant is its activity's; none is persisted); `readFileSync`, `statSync`, `existsSync` and `copyFileSync` take them on the QuickJS engine, and `app.readContent(uri)` reads them on every engine and from Go (`app.ReadContent`). Go: `app.Vibrate`, `app.HapticFeedback`, `app.LockOrientation`, `app.UnlockOrientation`, `app.SetSystemBars`, `app.PickMedia` and `tarve.Viewport().SafeArea`. With `TARVE_DEVICE=fake` the native library answers them deterministically (`native/src/device/fake.rs`).

The runtime runs as a NativeActivity. A TSX app is bundled like a txiki.js build and runs on the QuickJS-ng engine embedded in the runtime (`native/src/android/qjs.rs`). Its prelude provides timers, `fetch` (rustls), `WebSocket` (`ws:` and `wss:` over rustls, with `protocols` and the extra `headers` Bun and Node take: a `Host` replaces the URL's, `Connection` and `Upgrade` give way to the handshake's as in the `ws` package, `Sec-WebSocket-*` ones throw, values go out in Latin-1; `binaryType` `"nodebuffer"` as in Bun, `"arraybuffer"` or `"blob"`; no redirects, no proxy, no `permessage-deflate`, `wss:` trusts the bundled webpki roots only (user-installed and enterprise CAs are ignored), a message over 100 MiB fails the connection with close code 1009, and while the messages the app has not handled yet hold more than that the connection is not read), `TextEncoder`, `URL`, `crypto`, `Intl`, `Buffer`, `Blob`, and `node:fs`/`path`/`os`/`crypto` over the app's private storage (`os.homedir()` is the files directory, `os.tmpdir()` the cache; descriptors with `openSync`, `readSync`, `writeSync`, `fsyncSync` and `closeSync`, and `chmod`, `chown`, `access` and `realpath`, as on Linux), including `fs.watch` and `fs/promises` `watch` (with `maxQueue`/`overflow`) over inotify (`rename`/`change` and the entry's name, `recursive`, `persistent`, `ref`/`unref`, as Node reports them on Linux). A Go app is built as `libtarveapp.so` with the NDK and called through `TarveAndroidMain`. Touch acts as the pointer: tap to click, hold and drag, swipe to scroll; a long press on text selects a word, with selection handles and a floating Cut/Copy/Paste/Select All toolbar. The soft keyboard opens for focused inputs, Back requests a close, and the clipboard and `openExternal` go through the system, and `app.webSignIn({ url, cookieUrl, cookies })` opens a sign-in page (Google, OAuth) in the system WebView inside the app and resolves with the cookies of `cookieUrl` once signed in ([YouTube Music](https://github.com/omarcosr/youtube-music), built with Tarve, signs in to Google this way). Layout stays inside the system bars and the keyboard. While `<audio>`/`<video>` plays, the runtime keeps the app running in the background (a foreground service with a media notification, lock-screen and headset controls, and a wake lock): play and pause work on their own, and `app.systemMedia(...)` adds the title, artist, artwork and next/previous, which arrive as `systemMedia` events as on Windows.

Without a phone, `bun run android:emulator` starts a headless Android 15 emulator in Docker (google/android-emulator-container-scripts; WSL2 with KVM) at `localhost:5555`. Needs the Android SDK (build-tools and a platform, from `ANDROID_HOME`) and a JDK to sign. Go apps also need the NDK. APKs are signed with the debug keystore unless `--keystore` or `TARVE_ANDROID_KEYSTORE` (`TARVE_ANDROID_KEYSTORE_PASSWORD`, `TARVE_ANDROID_KEY_ALIAS`) names one. Node.js and txiki.js themselves do not run on the device; Bun does with `--runtime bun` (below). `<video>` plays through the platform's MediaPlayer, and the file dialogs open the system document picker (an opened document is copied into the app's cache; folders report an error, since Android hands apps documents, not paths). `app.notify` posts to the notification shade (see [Notifications](#notifications)). The tray is a no-op; desktop widgets, native menus and several windows are not available on Android.

## Renderers

`createApp` accepts `renderer: "auto" | "gpu" | "cpu"`.

| Mode | Windows | Linux |
| --- | --- | --- |
| `auto` | Uses the native D3D11/DXGI GPU renderer by default. | Uses the Vello/WGPU GPU renderer by default. |
| `gpu` | Uses D3D11/DXGI with Vello/WGPU fallback for initialization or recovery failures. If Vello cannot run on the available adapter, falls back to CPU. | Uses Vello/WGPU with the platform graphics backend selected by WGPU. If the adapter lacks Vello's required shader features, falls back to CPU. |
| `cpu` | Uses `vello_cpu + softbuffer`. | Uses `vello_cpu + softbuffer`. |

```tsx
const app = createApp(App, {
  renderer: "cpu"
});
```

An explicit renderer in `createApp` takes precedence over `TARVE_RENDERER`. `WGPU_BACKEND` can select a WGPU backend for development and diagnostics. On Windows, setting it also selects the Vello/WGPU path instead of the normal D3D11 renderer. An explicit `WGPU_BACKEND` keeps GPU failures strict instead of silently falling back to CPU, which makes backend-specific diagnostics reliable.

## Components

Tarve exports native primitives and higher-level controls from the main `@tarve/core` entry point.

| Area | Components |
| --- | --- |
| Window and layout | `Window`, `TitleBar`, `View`, `Row`, `Column`, `Scroll`, `ScrollArea`, `Portal`, `Resizable`, `AspectRatio`, `Direction` |
| Text and media | `Text`, `Typography`, `Image`, `Svg`, `Icon` |
| Inputs | `Input`, `TextArea`, `Checkbox`, `Switch`, `RadioGroup`, `Select`, `NativeSelect`, `Slider`, `InputOTP` |
| Buttons and feedback | `Button`, `ButtonGroup`, `Toggle`, `ToggleGroup`, `Badge`, `Progress`, `Spinner`, `Skeleton`, `Alert` |
| Overlays | `Modal`/`Dialog`, `AlertDialog`, `Popover`, `Tooltip`, `DropdownMenu`, `ContextMenu`, `Sheet`, `Drawer`, `HoverCard`, `CommandPalette` |
| Navigation | `Tabs`, `Accordion`, `Breadcrumb`, `Pagination`, `NavigationMenu`, `Menubar`, `Sidebar`, `Collapsible` |
| Data | `List`, `VirtualList`, `Table`, `DataTable`, `DataGrid`, `TreeView` |
| Rich content | `Markdown`, `Code`, `Diff` |
| App/chat UI | `Card`, `Field`, `Item`, `Empty`, `Questionnaire`, `Attachment`, `Message`, `Bubble`, `MessageScroller` |

The public API also includes lower-level composition primitives such as `Pressable`, declarative SVG elements, reusable `Style` helpers, component adapters, and desktop APIs exposed through `AppHandle`.

## Styling and themes

Tarve uses semantic theme tokens. `lightTheme` is the default; `darkTheme` can be selected per window and themes can be changed at runtime without recreating the native window.

```tsx
import { Button, Window, darkTheme, theme } from "@tarve/core";

function App() {
  return (
    <Window theme={darkTheme}>
      <Button
        style={{
          background: theme.colors.primary,
          hover: { background: theme.colors.primaryHover },
          focus: { outlineWidth: 2 },
          disabled: { foreground: theme.colors.mutedForeground }
        }}
      >
        Continue
      </Button>
    </Window>
  );
}
```

Every colour property (`background`, `foreground`, `borderColor`, `outlineColor`, rich-content and diff colours, state styles and the window background) accepts hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`), `rgb()`/`rgba()`, `hsl()`/`hsla()`, `oklch()`, `oklab()`, `lab()`, `lch()`, `hwb()`, `color()`, relative colours (`oklch(from var(--primary) l c h / 50%)`), `color-mix()` (theme tokens included), `light-dark()` (the theme's side), common names such as `transparent` or `white`, and theme tokens. Unsupported colour strings throw when the view is compiled instead of rendering black.

`transform` translates, scales, rotates and skews a node and its subtree: `{ x, y, scale, scaleX, scaleY, rotate, skewX, skewY, originX, originY }` (angles in degrees; the origin is a fraction of the box, the centre by default) or CSS syntax such as `"translateY(-2px) scale(1.02)"`. It is paint-only (layout does not move) but hit testing and hover follow the transformed box, and it transitions like other paint properties. `radius` takes a number or per-corner `{ topLeft, topRight, bottomRight, bottomLeft }`; `margin` sides take `"auto"` to centre a box or push it aside, as CSS auto margins do.

Borders accept `borderStyle` with the same values as `outlineStyle` (`dashed`, `dotted`, `double`, `groove`, `ridge`, `inset`, `outset`, `none`); non-solid styles apply when all four border widths are equal. Text, button labels, `Input` and `TextArea` accept `textShadow: { x, y, blur, color }`, an offset copy of the glyphs (`blur` is the CSS blur radius; 0 is a solid copy, larger values blur it identically on every renderer); it also works inside state styles such as `hover`.

Text wraps as CSS does: `wordBreak` (`normal`, `break-all`, `keep-all`) and `overflowWrap` (`normal`, `anywhere`, `break-word`) join `whiteSpace`, and `anywhere` also lets a flex item shrink past its longest word. `textOverflow` cuts a single line at the end (`ellipsis`), the start (`ellipsis-start`) or the middle (`ellipsis-middle`, for paths and file names); an `Input` shows the cut value at rest and the whole value while editing. `textIndent` moves the first line in (negative hangs it out), and `lineHeight` takes a multiple of the font size (`1.5`) or a length (`"20px"`). `textDecorationColor`, `textDecorationThickness` (px) and `textUnderlineOffset` (px below the baseline) style `textDecoration`. These, plus `padding` and `radius`, also apply to a run inside text: a run with a `background` and `padding`/`radius` gets its own rounded box on every line it wraps onto (CSS `box-decoration-break: clone`; its left and right padding go in 1/16px steps up to 4095.9375px), as in `<code style={{ background: "#eee", padding: { left: 4, right: 4 }, radius: 4 }}>`. `<TextArea wrap="off">` (or `style.whiteSpace: "pre"`) keeps each line whole and scrolls sideways.

`boxShadow` takes `{ x, y, blur, spread, color, inset }` or a list of up to 8 (the first paints on top). `blur` is the CSS blur radius; `spread` grows or shrinks the shadow and its corner radius; `inset` paints inside the padding box. Outer shadows are never drawn under their own box, so translucent backgrounds stay clean. Shadows do not affect layout, work in state styles such as `hover`, and render the same on D3D11, Vello GPU and the CPU renderer.

`filter` takes a CSS string (`"sepia(60%) blur(2px) hue-rotate(90deg)"`), a list of functions (`[{ grayscale: 1 }, { blur: 2 }]`) or the object form `{ blur, dropShadow }`. Every CSS filter function works but `url()`: `blur()`, `drop-shadow()`, `grayscale()`, `sepia()`, `saturate()`, `hue-rotate()`, `invert()`, `brightness()`, `contrast()` and `opacity()`, applied in written order with the Filter Effects matrices on sRGB channels, as Chrome does. A childless box whose paint the filter changes exactly as it would a layer's (a solid fill, or draws whose colours no colour function clamps where they overlap; with `blur()`, a single solid fill) recolours each of its draws and costs no offscreen layer; children (they may overlap, so they are recoloured together), drop-shadow, text, images, gradients and draws a colour function clamps draw the subtree into one layer first, and `opacity()` makes the subtree an opacity group as `opacity` does. Nodes without `filter` pay nothing. A `filter` in a state style (`hover`, `focus`, …) applies in that state, and `drop-shadow()` without a colour casts the current colour, as in CSS. `backdropFilter` takes `blur()` and the same colour functions (no `drop-shadow()`) in written order, however many, each result clamped: colour functions written before the blur run before it, several blurs compose into one, and a lone `saturate()` after the blur is the glass material's `saturate`. Glass without colour functions draws with the plain glass shader. Backdrop colour functions transition with the glass material when both sides list the same functions in order (the shorter list takes the longer one's extra functions at their identity amounts); `filter` itself changes without a transition.

`background` also takes a gradient, as a CSS string or an object: `"linear-gradient(135deg, #2563eb, #9333ea 80%)"`, `"linear-gradient(to top right, red, blue)"`, `"radial-gradient(circle at 25% 75%, #fff, #000)"`, `"repeating-linear-gradient(45deg, #000 0 6px, #fff 6px 12px)"`, `"conic-gradient(from 90deg at 30% 50%, red, blue 25%, red)"`, or `{ type: "linear", angle: 135, stops: ["#2563eb", { color: "#9333ea", offset: 0.8 }] }`. Angles accept `deg`, `rad`, `turn` and `grad`. Stop positions take `%` or `px` (object offsets: a number is a 0..1 fraction, strings take `px`/`%`); two positions make a hard stop, omitted ones are spread and positions never go back, as in CSS. Radial gradients take `circle`/`ellipse`, a size keyword (`closest-side`, `closest-corner`, `farthest-side`, `farthest-corner`, the default) or explicit radii (`circle 40px`, `ellipse 50% 20px`; object `size: 40` or `["50%", "20px"]`), and an `at` centre in keywords, percentages or `px`, including edge offsets such as `at right 10px bottom 20%`. Conic gradients take `from <angle>` (0 points up, clockwise) and the same `at` positions; their stops are angles (`deg`, `turn`, `rad`, `grad`) or `%` of a turn (object `{ type: "conic", from: 90, at: { x: 0.3, y: 0.5 }, stops }`, with number offsets as fractions of a turn). `repeating-linear-gradient`, `repeating-radial-gradient` and `repeating-conic-gradient` tile the stop pattern; patterns finer than a pixel paint their average colour. Stop colours accept the same colour syntax and theme tokens. With `transition`, gradients with the same kind, stop count, units, size and repeat mode animate stop by stop; anything else, including colour ↔ gradient, switches instantly, as in CSS. `borderColor` and `foreground` take the same gradients: a gradient border fills the ring between the border and padding boxes, and `dashed`, `dotted` and `double` borders paint their strokes with the gradient (CSS `border-image` would ignore `border-style` and paint a solid ring; Tarve keeps the style; `inset`/`outset`/`groove`/`ridge` shade the first stop), and gradient text on `Text` fills the glyphs with the gradient laid over the text box, like CSS `background-clip: text` (it is rasterized once and cached, so it renders identically everywhere; `Button` labels and icons use the first stop). Gradient lengths are `px` and `%` only: `em`, `rem`, viewport units (`vw`, `vh`, …) and `calc()` are not accepted there.

`hover` styles apply to any node under the pointer and to its ancestors, as CSS `:hover` does; the innermost interactive node still receives events. With `transition`, `opacity`, `radius`, `background`, `foreground`, `borderColor`, `boxShadow` and `textShadow` animate natively both on JS updates and on hover/active/focus/disabled changes, starting from the value on screen:

```tsx
<Column style={{
  background: "#ffffff",
  boxShadow: { y: 2, blur: 6, color: "#0f172a22" },
  hover: { background: "#eff6ff", boxShadow: { y: 14, blur: 28, color: "#2563eb44" } },
  transition: { all: { duration: 220, easing: "easeOut" } },
}} />
```

Both shadows also accept CSS syntax: `boxShadow: "inset 0 1px 2px rgba(0,0,0,.2), 0 8px 24px -4px #0003"` and `textShadow: "1px 2px #0006"` (or `"none"`). Lengths are `px`, `rem` (16 px) or unitless `0`; colours may be hex, `rgb()`/`rgba()`, `hsl()`/`hsla()`, a few names or theme tokens. Invalid strings throw when the view is compiled. Shadow lists of different lengths interpolate against transparent layers. `motionFrom` and AnimatePresence `enter`/`exit` accept numeric properties only.

Create derived themes with `createTheme` or `Theme.create`. Theme tokens cover surfaces, foregrounds, borders, focus outlines, selection, caret, scrollbars, modal overlays, rich-content colors, and control states.

Besides `hover`, `focus`, `focusVisible`, `active` and `disabled`, a style can carry `groupHover` (applied while an ancestor with `group: true` is hovered), `groupActive` (while such an ancestor shows `active`: it or a node inside it is pressed with the pointer over that node), `focusWithin` (while the box or a descendant has focus), `dark` (under a dark window theme), `first`/`last`/`odd`/`even` (by position among the parent's element children) , `sm`/`md`/`lg`/`xl`/`2xl` (window at least 640/768/1024/1280/1536 px wide; the app re-renders when the width crosses a breakpoint), `portrait`/`landscape` (the window's shape), `pointerCoarse`/`pointerFine` (a finger on Android, a mouse elsewhere) and `motionReduce`/`motionSafe` (the system's animation setting). These are folded by the reconciler, so the native tree never sees them. For layout decisions in code, `viewport()` returns `{ width, height, orientation, pointer, fontScale, reducedMotion }`; a view that reads it renders again when any of them changes.

## Tailwind classes

Tailwind CSS utility classes work on every element, with no CSS and no DOM: `class` (or `className`) compiles to the element's native `style` at the JSX call site, and `tw("…")` returns the same `Style` for component `style` props. Later classes win and an inline `style` wins over classes, as in CSS.

```tsx
import { Column, Text, Window, tw } from "@tarve/core";

function Card({ active }: { active: boolean }) {
  return (
    <Window>
      <div class="group flex flex-col gap-2 p-4 rounded-xl bg-card border border-border shadow-md hover:shadow-lg dark:bg-zinc-900 md:flex-row">
        <span class="text-sm font-semibold text-foreground group-hover:text-primary">Title</span>
        <div class={`px-3 py-1.5 rounded-md text-sm transition active:scale-95 ${active ? "bg-primary text-primary-foreground" : "bg-muted text-muted-foreground"}`} onClick={() => {}}>
          Action
        </div>
      </div>
      <Column style={tw("gap-1 p-3 rounded-lg border border-border", active && "bg-primary/10")}>
        <Text style={tw("text-xs text-muted-foreground")}>tw() composes like clsx</Text>
      </Column>
    </Window>
  );
}
```

The vocabulary follows Tailwind CSS 4 and is checked class by class against the real compiler (`packages/core/src/tailwind-parity.test.tsx`): layout (`flex`, `grid`, `items-*`, `self-*`, `content-*`, `justify-*`, `place-*`, `gap-*`, `gap-x/y-*`, `space-x/y-*`, `inset-*`, `start-*`/`end-*`, `z-*`), spacing and sizing (the 4 px scale, fractions, `full`, the container scale on `w-*`/`min-w-*`/`max-w-*`, `mx-auto`, arbitrary `[12px]`/`[50%]`), the full colour palette (Tailwind 4's OKLCH colours mapped into sRGB) with `/opacity` modifiers, theme tokens (`bg-primary`, `text-muted-foreground`, `border-border`, also with `/opacity`), typography (`text-sm/6`, `font-*`, `leading-*` (a length stays px), `tracking-*`, `text-justify`, `truncate`, `line-clamp-*`, `indent-*`, `break-all`/`break-keep`/`break-words`/`break-normal`, `wrap-anywhere`/`wrap-break-word`/`wrap-normal`, decorations with `decoration-<colour>`, `decoration-<px>` and `underline-offset-*`), borders and radii per side and corner, `shadow-*` and `inset-shadow-*` with colours, `text-shadow-*`, `ring-*`, `outline-*`, `opacity-*`, `cursor-*`, `select-*`, `pointer-events-*`, `overflow-*`, `object-*`, `aspect-*`, transforms (`scale-*`, `translate-*`, `rotate-*`, `skew-*`, `origin-*`), transitions (`transition`, `duration-*`, `delay-*`, `ease-*`), `animate-spin`, gradients (`bg-linear-to-r`, `bg-linear-45`, `bg-radial`, `bg-conic`, `from-*`/`via-*`/`to-*` with positions), `blur-*`, `grayscale`, `sepia`, `invert`, `saturate-*`, `brightness-*`, `contrast-*`, `hue-rotate-*` (the `filter` list, in Tailwind's order), `backdrop-blur-*`/`backdrop-saturate-*` (as the Liquid Glass material) with `backdrop-grayscale`, `backdrop-sepia`, `backdrop-invert`, `backdrop-brightness-*`, `backdrop-contrast-*`, `backdrop-opacity-*`, `backdrop-hue-rotate-*` and the variants `hover:`, `focus:`, `focus-visible:`, `focus-within:`, `active:`, `disabled:`, `group-hover:` and `group-active:` (with `group`), `dark:`, `first:`/`last:`/`odd:`/`even:`, `sm:`…`2xl:`, `portrait:`/`landscape:`, `pointer-coarse:`/`pointer-fine:` and `motion-reduce:`/`motion-safe:`.

What has no native counterpart is dropped rather than approximated: `inline`/`table`/`float` layouts, `fixed`/`sticky`, min/max-content widths, viewport-unit classes (`h-screen`, `w-[50vw]`; a `style` length takes `"100vh"` or `"50vw"` instead), the `drop-shadow-*` filter (`blur-*`, `grayscale`, `sepia`, `saturate-*`, `hue-rotate-*`, `invert`, `brightness-*`, `contrast-*` and their `backdrop-*` forms work, a variant adding its functions to the element's as Tailwind's variables do), blend modes, lists, columns, pseudo-elements (`before:`, `placeholder:`, `selection:`), `print:`/`motion-*:`/`rtl:`, `peer-*`, `has-[]`, arbitrary properties (`[mask-type:luminance]`) and `calc()` lengths. A few classes map to the closest native notion: `inline-flex` is `flex`, `static` is `relative`, `space-x/y-*` is a flex gap, `ring-*`/`outline-*` are both the outline, `backdrop-*` is the glass material (blurred and saturated by the D3D11, Vello GPU and CPU renderers; `@tarve/headless`'s WebAssembly build paints only the tint), and `ease-*`/`delay-*` animate nothing without a duration, as CSS does. The `tailwind` example is a live playground.

## Native motion

Tarve transitions retained native values without a Bun timer or per-frame TSX render. Bun sends the new target once; Rust owns interpolation, layout/paint invalidation, frame scheduling, retargeting, and completion.

Transitions animate the numeric `width`, `height`, `top`, `right`, `bottom`, `left`, `opacity` and `radius`, and also `background`, `foreground`, `borderColor`, `boxShadow`, `textShadow`, `transform` and `glass`. They can use `linear`, `ease`, `easeIn`, `easeOut`, `easeInOut` or `spring` (a damped spring with one soft overshoot, settled at the end of the duration), with optional duration and delay in milliseconds.

```tsx
<View
  id="details-panel"
  motionFrom={{ opacity: 0, width: 240 }}
  onTransitionEnd={({ property }) => {
    console.log(`${property} finished`);
  }}
  style={{
    width: expanded ? 420 : 280,
    opacity: expanded ? 1 : 0.72,
    radius: 16,
    transition: {
      width: { duration: 220, easing: "easeOut" },
      opacity: { duration: 160, easing: "linear" },
      radius: { duration: 220, easing: "easeOut" },
    },
  }}
/>
```

Changing a target while it is already moving retargets from the current interpolated value, so the node does not jump back to its previous declarative target. `motionFrom` is mount-only: it provides the initial numeric value when a native node is first created.

`easing` also takes the CSS timing functions `"cubic-bezier(x1, y1, x2, y2)"` and `"steps(n, jump-start | jump-end | jump-none | jump-both)"` (as CSS computes them), in style objects, CSS `transition` strings (Svelte) and Tailwind (`ease-[cubic-bezier(0.34,1.56,0.64,1)]`). A spring object is stepped natively until it comes to rest, whatever the `duration`: physical as Framer Motion's, `{ type: "spring", stiffness: 300, damping: 20, mass: 1, velocity: 0 }`, or perceptual as SwiftUI's, `{ type: "spring", duration: 400, bounce: 0.2 }` (bounce 0 is critically damped, above 0 overshoots). Retargeted mid-flight, a spring keeps the velocity it has.

`layout` animates a node's moves between layouts (FLIP, done natively): when an update puts it in another box (siblings inserted or removed, a keyed reorder, a new size), it is laid out there at once and painted and hit-tested from where it was, moving with `transition.layout` (else `transition.all`, else 200 ms `ease`; springs included). Its box (background, border, shadow) paints at the animated size while what it holds keeps the new layout unscaled, so text never stretches; children ride along, and a `layout` child moves only by its own change inside its `layout` parent. A new move interrupts a running one from where it is. Window resizes, other boxes' transitions and reduced motion move it at once.

```tsx
{items.map(item => (
  <Row key={item.id} id={item.id} layout style={{ transition: { layout: { easing: { type: "spring", stiffness: 400, damping: 30 } } } }}>
    <Text>{item.title}</Text>
  </Row>
))}
```

Use `AnimatePresence` when a node must stay mounted long enough to finish an exit transition. Keep the presence boundary rendered and toggle `present`; removing the boundary itself cannot retain its child for exit.

```tsx
<AnimatePresence
  id="details-presence"
  present={detailsOpen}
  enter={{ opacity: 0 }}
  exit={{ opacity: 0 }}
  transition={{ opacity: { duration: 180, easing: "easeOut" } }}
>
  <Card id="details-card" style={{ opacity: 1 }}>
    <Text>Project details</Text>
  </Card>
</AnimatePresence>
```

When `hover`, `focus`, `focusVisible`, `active` or `disabled` changes, only paint properties transition (`opacity`, `radius`, colours, shadows, `transform`, `glass`); layout properties in those overrides (`width`, `height`, `top`, `right`, `bottom`, `left`) apply immediately and animate only on JS updates.

## Audio and video

`<audio>` and `<video>` work like HTMLMediaElements, played by the native runtime: `src` (path, `file://`, `data:` or a streamed `http(s)://` URL), `autoPlay`, `loop`, `muted`, `volume`, `controls` (a default control bar) and, on `<video>`, `fit` (`contain`, `cover`, `fill`, `none`). Events: `onLoadedMetadata`, `onPlay`, `onPause`, `onTimeUpdate`, `onSeeked`, `onEnded` (`{ currentTime, duration, paused, videoWidth, videoHeight }`) and `onError(message)`. `app.media(id)` gives `play`, `pause`, `seek`, `setVolume` and `setMuted`.

```tsx
<video id="film" src="https://example.com/film.mp4" autoPlay muted loop controls fit="cover" style={{ width: "100%", height: 400 }} />
<audio id="song" src={track.url} autoPlay onEnded={next} onError={reload} />
```

Video uses the platform decoder: Media Foundation on Windows (GPU textures sampled directly by the D3D11 renderer, on their own composition layer), GStreamer on Linux, MediaPlayer on Android; macOS is not supported yet. Audio is decoded by Symphonia and follows output-device changes. Remote files stream with HTTP range requests and retries, through the system's proxy and certificate store as [remote images](#images) do. `app.systemMedia({ title, artist, artwork, playing, duration, position, onAction })` connects the system media controls and media keys (SMTC on Windows, an MPRIS player on Linux's session bus that desktop shells, lock screens and `playerctl` control: play, pause, next, previous and seek come back to `onAction`); on Android playback continues in the background with a media notification. `systemMediaSessions()`, `controlSystemMediaSession()` and `onSystemMediaSessionsChange()` read, control and follow other apps' sessions (Windows' media sessions, the MPRIS players on Linux; `[]` on macOS and Android).

## 3D scenes

`<scene>` is a laid-out box (style sizes, rounds, clips, fades and transforms it) whose children are native 3D entities: `<group>`, `<camera>`, `<light>`, `<mesh>`, `<model>` and `<instances>`, also exported as `Scene`, `Group`, `Camera`, `Light`, `Mesh`, `Model` and `Instances`, and its GPU resources and compute passes (`<buffer>`, `<texture>`, `<compute>`, exported as `GpuBuffer`, `GpuTexture` and `Compute`; see [GPU compute and shaders](#gpu-compute-and-shaders)). Entities are valid only inside a scene, at any depth, and are not laid out: each composes its transform with its parent's. Coordinates follow Bevy (right-handed, Y up, metres); colours are CSS colours.

- `<scene>`: `background` (clear colour, transparent by default), `ambient={{ color, intensity }}`, `msaa` (`1` or `4`, default 4), `tonemapping` (default true), `bloom`. The box itself takes ordinary pointer props (`onClick`, `onPointerMove`, `onSize`) when no orbit drag takes the press, and `onError({ message })` when the scene cannot render (a library built without `scene3d`, no GPU, a failure inside the 3D renderer).
- Every entity: `position`, `rotation` (Euler radians, XYZ), `scale` (number or `[x, y, z]`), `visible`, `spin` (radians per second, turned natively with no JS per frame) and `transition={{ duration, easing }}` (ms; `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`), which animates `position`, `rotation` and `scale` changes natively.
- `<camera>`: `projection` (`perspective` or `orthographic`), `fov` (degrees, default 50), `near`, `far`, `lookAt`, `orbit` (`true` or `{ target, minDistance, maxDistance, autoRotate }`: drag rotates, wheel zooms, right-drag pans). The first camera in document order is the active one.
- `<light>`: `type` (`directional`, `point` or `spot`), `color`, `intensity` (lux for directional lights, lumens for point and spot), `range`, `angle` (spot, radians), `shadows`.
- `<mesh>`: `geometry` (`{ type: "box", size }`, `sphere` `{ radius, segments }`, `plane` `{ size: [w, d] }`, `cylinder` `{ radius, height }`, `torus` `{ radius, tube }`, `capsule` `{ radius, length }`) and `material` (`color`, `metallic`, `roughness`, `emissive`, `emissiveIntensity`, `opacity`, `unlit`, `texture`: an image path, `blend`, `side`, `shader`), and `onError({ message })` when the texture cannot load (no such file, not an image) or the shader fails: the mesh then draws without it. `blend`: `"normal"` (default; opaque, or blended when the colour's alpha or `opacity` is below 1), `"alpha"` (always alpha-blended) or `"additive"`, which adds the material's light to what is behind it, as three.js's `AdditiveBlending` does, for fire, sparks and glows; `"alpha"` and `"additive"` write no depth, and the alpha (the texture's, `opacity`) weighs them. `side`: the faces drawn, `"front"` (default), `"back"` or `"double"`. `shader` draws the surface with the app's WGSL (below).
- `<model>`: `src`, a `.glb`/`.gltf` file (a relative path, and a material `texture`, resolve against the app as an image `src` does), `animation={{ clip, loop, speed, playing }}` (`clip`: a name or an index), `material` (as a mesh's, `shader` included, worn by every mesh in the file in place of its own; removing it gives them back), `vertices` (a `<buffer>` name: each frame its meshes' world-space vertex positions, skinned and animated, are written into it), `indices` (a `<buffer>` name: its triangles are written into it as `u32` indices of those vertices), `onLoad({ clips, vertices, triangles })` with the file's clip names, its meshes' vertex count and their triangle count, and `onError({ message })`, also when the file's scene cannot be spawned.
- `<instances>`: `geometry`, `material` and `onError` as a mesh, and `instances`, a `number[]` or `Float32Array` of 7 numbers per copy (`x, y, z, rx, ry, rz, scale`), drawn GPU-instanced. With `billboard`, every copy turns each frame to face the camera, as three.js's sprites do: a `plane` shows its face with the texture's top up, `rz` turns it in place and `rx`, `ry` are ignored. With `blend: "additive"` and a soft texture, billboards make fire, smoke and spark particles.

Meshes, models and instances are picked natively: `onClick`, `onPointerEnter` and `onPointerLeave` receive `{ id }`, plus the copy's `index` on `<instances>`. Changing a prop patches only that entity's node.

```tsx
<scene style={{ width: 640, height: 400, radius: 12 }} background="#0f1117" ambient={{ intensity: 300 }}>
  <camera position={[0, 2, 6]} lookAt={[0, 0.5, 0]} orbit={{ autoRotate: 0.2 }} />
  <light type="directional" rotation={[-0.8, 0.4, 0]} intensity={8000} shadows />
  <mesh geometry={{ type: "plane", size: [10, 10] }} material={{ color: "#2a2f3a" }} />
  <group position={[0, 0.5, 0]} spin={[0, 0.6, 0]}>
    <mesh geometry={{ type: "box" }} material={{ color: selected ? "tomato" : "#8ab4ff", roughness: 0.4 }}
      position={[selected ? 1 : 0, 0, 0]} transition={{ duration: 300, easing: "ease-out" }} onClick={() => setSelected(!selected)} />
  </group>
  <model src="./robot.glb" position={[-2, 0, 0]} animation={{ clip: "Walk" }} onLoad={({ clips }) => console.log(clips)} />
  <instances geometry={{ type: "sphere", radius: 0.05 }} material={{ color: "#ffd166" }} instances={stars} onClick={({ index }) => pick(index)} />
</scene>
```

Bevy 0.20.1 renders scenes inside the native library (cargo feature `scene3d`, on by default). On a Vello window a scene shares Vello's wgpu device and is composited into the frame without a copy; on D3D11 and CPU windows it renders on a Bevy device of its own and is read back into the frame. A scene that failed tries again when its settings or entities change, as an image does when its `src` changes, and a lost GPU device is made again. `app.stats()` times scene work in its `scene` phase.

`scene3d` adds about 42.7 MB to the native library (the release DLL is about 74 MB). `tarve build` leaves it out of apps that use no `<Scene>`; in such a library a scene fires `onError`. Examples: `fox` (an animated glTF model), `instancing` and `scene-ui`.

### GPU compute and shaders

A scene offers the GPU as WebGPU does: named resources, compute passes and material shaders in the app's own WGSL, from which an app builds simulations and effects (a fluid, a ray-marched volume, particles fed by an animated model) with no JS per frame. Nothing is allocated for them until a scene holds one.

- `<buffer name size data dataType>`: a storage buffer of `size` bytes (at least `data`'s), zeroed or starting with `data` (`number[]`, `Float32Array`, `Uint32Array` or `Int32Array`; `dataType` `"f32"` (default), `"u32"` or `"i32"`, set by an integer typed array). New `data` that keeps its size is written into it; a new size (`size`, or `data`'s length without one) makes it again.
- `<texture name size dimension format>`: a 2D (`size={[w, h]}`) or 3D (`size={[w, h, d]}` or `dimension="3d"`) texture, `format` `"rgba16float"` (default), `"rgba8unorm"`, `"rgba32float"`, `"r32float"` or `"rg32float"`; sampled, or written as a storage texture. A changed description makes it again. Linear sampling of the 32-bit float formats needs a GPU with `FLOAT32_FILTERABLE` (`textureLoad` and `"nearest"` work everywhere).
- `<compute code entry workgroups bindings uniforms>`: `code`'s `entry` (default `"main"`) dispatched `workgroups` (`[x, y, z]` or `x`) each frame the scene renders, after its animations and transforms and before it is drawn, in tree order. A scene holding a compute pass renders every frame while it is mounted, as a `requestAnimationFrame` loop would. Ping-pong is two passes with swapped bindings; repeated steps are repeated passes.
- `material.shader={{ code, fragment, vertex, bindings, uniforms }}` on `<mesh>`, `<instances>` and `<model>`: `code` defines `fn fragment(in: VertexOutput) -> vec4<f32>` (the colour drawn; another name with `fragment`), and optionally a vertex function named by `vertex`, `fn(vertex: Vertex) -> VertexOutput`. Without one, Bevy's mesh vertex stage runs, skinning and morph targets included, so animated models stay animated. `blend` and `side` apply (`"normal"` draws it opaque); a shader surface casts no shadow and is not in the depth prepass.
- Removing a node frees its resource or stops its pass; what binds a resource that went reports it in its `onError`. WGSL that does not compile, an `import` of a module that does not exist, a size or format the GPU cannot hold, a binding naming no resource, a second `<buffer>` or `<texture>` of a name already held, and a pipeline the GPU would refuse (a vertex function using a binding the shader writes, a `type` larger than its buffer, more bindings than a stage may hold with Bevy's own, linear sampling of a format this GPU cannot filter) reach the node's `onError` once, not again until it or the resources change; the scene renders on.

`bindings` names each WGSL variable and declares it for the code (no `@group`/`@binding` to write): `{ buffer, access, type }` is a `var<storage, read>` (`read_write` for `access: "write"` or `"read_write"`) of `type` (default `array<f32>`); `{ texture, access }` is a `texture_2d<f32>`/`texture_3d<f32>` when `"sampled"` (default) or a `texture_storage_2d/3d<format, access>` for `"read"`, `"write"` or `"read_write"` (`read_write` only for formats the GPU allows, such as `r32float`); `{ sampler, address }` is a `sampler`, `"linear"` or `"nearest"`, `address` `"clamp"` (default), `"repeat"` or `"mirror"`. `uniforms` (1–4 numbers each, or 16 for a `mat4x4<f32>`) become one `var<uniform> uniforms` read as `uniforms.<name>`; new values only rewrite it. Compute code also has `time()` and `delta_time()` (seconds). Material code has Bevy's `Vertex` and `VertexOutput` (`position`, `world_position`, `world_normal`, `uv`, `instance_index`), `camera_position()`, `time()`, `delta_time()`, `world_to_clip(p)`, `world_from_local(in.instance_index)`, `local_from_world(in.instance_index)`, `copy_index(in.instance_index)` (the `<instances>` copy) and `standard_vertex(vertex)` (Bevy's vertex stage, for a vertex function that changes its output). Material `code` may begin with WESL `import`s of Bevy's shader library (`import bevy_render::maths::PI;`).

A compute pass fills a 3D texture each frame; a box ray-marches it from the camera, additively:

```tsx
const fill = `@compute @workgroup_size(4, 4, 4)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let p = vec3<f32>(id) / 64.0 - 0.5;
  let d = max(0.0, 0.5 - length(p)) * (0.75 + 0.25 * sin(time() * 4.0));
  textureStore(volume, id, vec4<f32>(uniforms.color * d, d));
}`;
const march = `fn fragment(in: VertexOutput) -> vec4<f32> {
  let to_box = local_from_world(in.instance_index);
  let eye = (to_box * vec4<f32>(camera_position(), 1.0)).xyz;
  var p = (to_box * in.world_position).xyz;
  let step = normalize(p - eye) / 32.0;
  var light = vec3<f32>(0.0);
  for (var i = 0; i < 64; i++) {
    let uvw = p + 0.5;
    if any(uvw < vec3<f32>(0.0)) || any(uvw > vec3<f32>(1.0)) { break; }
    light += textureSampleLevel(density, bilinear, uvw, 0.0).rgb / 8.0;
    p += step;
  }
  return vec4<f32>(light, 1.0);
}`;

<scene style={{ width: 640, height: 400 }} background="#000000" bloom>
  <camera position={[0, 0, 3]} orbit />
  <texture name="density" size={[64, 64, 64]} />
  <compute code={fill} workgroups={[16, 16, 16]} uniforms={{ color: [1, 0.45, 0.1] }}
    bindings={{ volume: { texture: "density", access: "write" } }} />
  <mesh geometry={{ type: "box" }} material={{ blend: "additive", shader: { code: march,
    bindings: { density: { texture: "density" }, bilinear: { sampler: "linear" } } } }} />
</scene>
```

`<model vertices="points">` with `<buffer name="points" size={vertices * 16} />` (its `onLoad`'s `vertices`) gives compute passes the model's surface as it moves: binding `{ buffer: "points", type: "array<vec4<f32>>" }` reads one `vec4<f32>` (w = 1) per vertex, the file's meshes in order. Skinning is applied, morph targets are not. `<model indices="tris">` with `<buffer name="tris" size={triangles * 12} />` adds its triangles, as three.js's `geometry.index`: `{ buffer: "tris", type: "array<u32>" }` holds 3 indices into those vertices per triangle (each mesh's offset by the vertices before it; a mesh without indices draws its vertices in order; a triangle strip is listed as three.js's GLTFLoader lists it, every other triangle's corners reversed to keep its winding, degenerate triangles kept; meshes of lines or points are left out), as many whole triangles as the buffer holds. They are written when the model is spawned, and again when the buffer is made again or `indices` names another. Limits: the GPU's own (bindings per stage, buffer and texture sizes, formats it can store), a material cannot read the scene's depth or colour, buffers are not read back to JS, and a pass's compilation runs off the frame, so its first frames may run without it.

## Rich content

`Markdown`, `Code`, and `Diff` are native leaf nodes, so large documents do not expand into thousands of TSX children.

```tsx
<Column
  highlight={{ query: search, activeIndex: currentMatch }}
  onHighlight={({ matchCount }) => {
    totalMatches = matchCount;
  }}
>
  <Markdown source={document} />
  <Code
    code={snippet}
    language="tsx"
    showLineNumbers
  />
  <Diff
    source={patch}
    wordDiff
    maxLines={expanded ? undefined : 80}
    onShowMore={() => {
      expanded = true;
    }}
  />
</Column>
```

`Markdown` supports GFM structure including tables, task lists, links, quotes, lists, inline code, and fenced code. Embedded HTML is displayed as literal text.

`Code` supports syntax highlighting through Syntect, optional `language`/`path` detection, selectable text, line numbers, and horizontal scrolling.

`Diff` accepts either a unified/Git patch in `source` or an `oldText`/`newText` pair. It supports word-level changes, per-file sections, collapsible paths, line limits, line-click events, and selection/copy without diff chrome.

`createTextSearchController` and `findRanges` provide search/navigation helpers for `Text`, `Markdown`, `Code`, and `Diff`.

## App icon and metadata

Name, icon and publisher live in the app's `package.json` under `"tarve"`; `tarve build`, `tarve run` and `tarve dev` read them, and CLI flags (`--name`, `--version`, `--icon`, `--publisher`, `--copyright`, `--description`, `--app-id`) override them.

```json
{
  "name": "pulse",
  "version": "1.2.0",
  "tarve": {
    "name": "Pulse",
    "description": "System monitor",
    "publisher": "Example Inc.",
    "copyright": "© 2026 Example Inc.",
    "icon": "assets/icon.png",
    "appId": "Example.Pulse"
  }
}
```

A monorepo of apps sets per-entry values under `"tarve": { "apps": { "pulse/pulse.tsx": { … } } }`. The icon is a square PNG (256 px or larger) or an `.ico`: on Windows the build writes a multi-size icon and the version info into the `.exe`, for Bun and Node builds alike; on Linux it writes `<App>.desktop` and `<App>.png` beside the binary. At run time the window and taskbar use the same icon, and `appId` names the app in media controls and notifications. `createApp(view, { icon })` sets the window icon directly.

## Images

`Image` accepts local paths, `http(s)://` URLs, data URLs, encoded PNG/JPEG/WebP/SVG bytes, and raw RGBA8 pixels. Raw RGBA is sent directly to the native image cache, so live pixel updates do not require a PNG encode/decode round trip.

An animated GIF, APNG or WebP plays as in a browser: each frame for its delay (one of 10 ms or less shows for 100 ms), as many times as its loop count says, disposed and blended as its frames say, from a file, a URL, a data URL or bytes alike. It plays only while it is on screen and its window can be seen; scrolled away, in a hidden, minimized or covered window, or `paused`, it presents no frames, and when nothing on screen animates the window presents none. Shown again, it plays on from the frame it stopped on, as a browser does. A covered window is told apart on Windows by the runtime itself (windows above it that hide all of its client area; see-through and shaped windows do not count), and on macOS and X11 by the system. Wayland tells an app neither that it is covered nor that it is minimized, so there frames go on decoding at their delays and are presented as far as the compositor asks for frames (most ask none of a window nobody sees). On Android an app in the background has no surface and, like a minimized window, wants no frames; one partly covered (split screen, a dialog) plays on. `paused` (on `Image` and `<img>`) holds the frame it shows; setting it back to `false` plays on from there. Under the system's reduced-motion setting it shows its first frame (of an APNG, its first animation frame, not a separate default image). A GIF cut short after a whole frame (its trailer missing) plays and loops as far as it goes. Frames are decoded one at a time as they come due, from one copy of the encoded file kept in memory however many nodes show it (never evicted while it plays, never read from disk on the UI thread): a playing image holds its canvas and the frame shown (two RGBA images of its size), one frame's decode buffer and, for a frame that restores what it covered, that area of the canvas, whatever its number of frames, and allocates nothing per frame. An image off screen keeps only its place in the timeline; shown again, it decodes up to that frame from the kept file. A still image costs what it did: its header says it is still, and nothing more is kept or done for it.

SVG, as an `Image` source or an inline `<Svg>`, draws `<text>`, `<tspan>` and `<textPath>` (font family, size, weight and style, fill and stroke, `text-anchor`, `letter-spacing`, transforms) in the app's fonts: the system's and those registered with `fontFaces`. A family that is not found falls back to serif, then sans-serif, as in a browser. Its text is laid out by the text engine, in the engine's own font collection (no font index or shaper of its own), and only when an SVG has text, so an SVG without text costs nothing extra. The first SVG with text adds about 0.5 MB of private memory on Windows (layout and outline buffers); a later one about 0.1 MB. SVG also follows the window as a browser does: `@media (prefers-color-scheme: dark)` rules in its `<style>` apply when the window's theme is dark (its background is dark), and `currentColor` is the node's text colour (`color`, inherited). When the theme or that colour changes, only the SVGs that use them redraw; each keeps up to four rasters, one per scheme and colour, and more while one frame draws it in more looks than that.

A photo shows turned and mirrored as its EXIF orientation says, and lays out at that size, as browsers show images by default (CSS `image-orientation: from-image`, the initial value): in `Image` and `<img>` and in what a canvas draws (`drawImage`, `createPattern`, `createImageBitmap`). Tarve has no `image-orientation` style, so `image-orientation: none` (the stored pixels as they are) is not available.

`createImageBitmap` follows the HTML Standard ([crop bitmap data to the source rectangle with formatting](https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#cropped-to-the-source-rectangle-with-formatting)): an image's bitmap data is its media data as it shows, turned (its `naturalWidth` and `naturalHeight` are the turned size, and `"from-image"` needs "no extra step"), the crop rect is placed on that, and `"flipY"` flips the result. So `createImageBitmap(image, sx, sy, sw, sh)` holds what `drawImage(image, 0, 0)` shows in that rect, for every EXIF orientation, and a crop of an ImageBitmap made from it is the same. Two places where Chromium differs (checked with Chrome 158):

- Chromium crops a JPEG whose EXIF turns it a quarter turn with no mirror (orientations 6 and 8) from the opposite corner of the turned image: it gives the rect at (width − sx − sw, height − sy − sh). It does the same when cropping an ImageBitmap made from such a JPEG. Tarve crops at (sx, sy), as the spec says and as Chromium does for the other orientations.
- The spec's `ImageOrientation` enum is `"from-image"` and `"flipY"`. `"none"` was renamed `"from-image"` and will come back with another meaning, so Tarve rejects it with a `TypeError`, as WebIDL does for a value outside an enum. Chromium still accepts it as `"from-image"`.

```tsx
<Image
  src={{
    rgba: previewPixels,
    width: 640,
    height: 360,
    cacheKey: "live-preview",
  }}
  width={640}
  height={360}
  fit="contain"
/>
```

A URL is fetched and decoded natively, off the UI thread, the first time the image is painted, like `loading="lazy"`: covers further down a list or in a closed panel cost nothing until they scroll in. Until then the image shows its `placeholderBackground`; once decoded it lays out again with its intrinsic size. At most six downloads run at once. Responses go to a disk cache (256 MB, oldest out first) as their headers allow, so they survive a restart: fresh for `Cache-Control: max-age` (else until `Expires`); once stale, one with an `ETag` or `Last-Modified` is reused after the server answers `304 Not Modified`, and while the server cannot be reached it shows stale unless it said `no-cache` or `must-revalidate`; `no-store` and `private` responses are never kept (and replace a kept one). These requests, and media streams, send the User-Agent `<name>/<version> (tarve/<version>)`: the app's own name for itself is `createApp`'s `userAgent` (by default its package name and version, else its app id); `fetch`, the updater and WebSocket connections don't send it. `onLoad({ src, width, height })` runs the first time the image draws a source's pixels (only images with the handler report it), `onError` when it fails.

```tsx
<Image src="https://example.com/cover.webp" width={152} height={152} fit="cover" />
```

Native downloads (image URLs, `<audio>` streams and, on Windows, `<video>` streams; on Linux GStreamer fetches `<video>` itself) follow the system's proxy settings and trust the system's certificates. A proxy in `ALL_PROXY`, `HTTPS_PROXY` or `HTTP_PROXY` (with `NO_PROXY`) wins; otherwise, on Windows, the user's settings as WinHTTP reads them: automatic detection (WPAD), the configuration script (PAC) and the manual proxy with its exceptions; on Linux, the XDG desktop portal's proxy resolver (`org.freedesktop.portal.ProxyResolver`), which answers with GNOME's or KDE's settings, PAC included (with no portal, connections go straight to the host; a portal that fails to answer fails the request, which asks again next time). The system is asked about an origin on one lookup thread, never at startup: when an update gives an image a remote source, else with the origin's first request (the first document's images: once painted; a media element's: when it loads), and its answer is kept for a minute; a request waits for that answer within its connect timeout, so nothing reaches a host before its route is known. The first lookup of a process loads the system's proxy settings (a few milliseconds on Windows), which that request waits for. On Windows a configuration script that does not answer within 20 s fails the requests waiting for it, and the next request asks again. `localhost` and loopback addresses never go through a proxy, the environment's included. HTTP, HTTPS and SOCKS proxies work: plain `http://` requests go to an HTTP proxy in absolute form, `https://` ones through a CONNECT tunnel. A proxy that cannot be reached hands over to the next one a script lists; one that is reached and then refuses or cuts the connection is not routed around. A script's entry this client cannot use is skipped, never turned into `DIRECT` (on Windows a script's `SOCKS` is SOCKS4, and WinHTTP drops `SOCKS4`, `SOCKS5` and `HTTP` entries), so an answer of only such entries fails the request. A proxy that asks for credentials gets them only from its URL, percent-decoded (the environment's, or the one Linux's desktop settings give), so Windows NTLM/Kerberos proxy authentication is not supported. Certificates are checked against the bundled Mozilla roots and, when those do not know the issuer, against the system's store: Windows' (the user's and the machine's roots, enterprise and group policy roots included) or Linux's CA bundle (`SSL_CERT_FILE`/`SSL_CERT_DIR` when set). On macOS (not a shipped target) and Android the system proxy and certificate store are unsupported: only the environment's proxy and the bundled roots apply. `loadImageSource` uses the JS runtime's `fetch` and its proxy rules.

To load bytes yourself (for an `AbortSignal`, a payload limit or to process them), `loadImageSource` fetches into a bounded in-process LRU cache:

```tsx
const controller = new AbortController();
const avatar = await loadImageSource("https://example.com/avatar.webp", {
  signal: controller.signal,
});

render(() => <Image src={avatar} width={96} height={96} fit="cover" />);
```

The native decoded-image cache is bounded and renderer-side image caches retain only images used by the current scene/frame.

## Canvas

`<canvas width height onDraw={ctx => …}>` takes the Canvas 2D API: paths and `Path2D` (also from SVG path data), `fill`/`stroke`, `clip`, `isPointInPath`/`isPointInStroke`, linear and radial gradients, caps, joins and dashes, transforms, `save`/`restore`, `globalAlpha`, `clearRect`, `fillText`/`strokeText` with the CSS `font` shorthand and the text state (`direction`, `letterSpacing`, `wordSpacing`, `fontKerning`, `fontStretch`, `fontVariantCaps`, `textRendering`), `measureText`, `reset`, `getContextAttributes` (`getContext("2d", { alpha: false })` makes an opaque canvas), `isContextLost`, `drawFocusIfNeeded` (a Tarve canvas has no fallback content, so it draws nothing), `scrollPathIntoView`, `drawImage` (with a source rect, of an image or of another mounted canvas), `createImageData`/`putImageData` and `getImageData`; `app.canvas(id)` also gives `toDataURL` and `toBlob`. As in HTML, a canvas is a bitmap of `width`×`height` pixels: the context records its calls as a compact binary list, and native draws each list on the bitmap once, with the same CPU rasterizer (vello_cpu, shaping text with Parley) whatever renderer shows the window (D3D11, Vello, CPU, the browser build), so a canvas holds the same pixels on each. The window shows the bitmap scaled to the canvas's CSS box (`style` width and height, the bitmap's size by default), filtered bilinearly as browsers do; a canvas that does not change costs nothing per frame. The element's `onDraw` drawing is its whole bitmap; a re-render that draws the same sends nothing.

For animation, draw into the canvas's persistent context instead of re-rendering. What it draws between frames reaches the canvas once per frame, at `requestAnimationFrame` timing, as one list; a canvas that draws nothing asks for no frames, and a frame that clears the canvas and draws what the last one did sends nothing:

```tsx
const app = createApp(() => <Window><canvas id="chart" width={600} height={300} /></Window>);
const ctx = app.canvas("chart").getContext("2d");
app.requestAnimationFrame(function frame(time) {
  ctx.clearRect(0, 0, 600, 300);
  ctx.fillRect(300 + Math.sin(time / 300) * 200, 140, 20, 20);
  app.requestAnimationFrame(frame);
});
```

The bitmap keeps what was drawn until `clearRect`, `putImageData` or an opaque fill replace it. `getImageData(x, y, width, height)` returns its pixels (straight-alpha RGBA, transparent black outside it) synchronously, after the calls made so far; it reads a canvas drawn through `app.canvas(id)`. A new `width` or `height` resizes the context the app holds and, as in HTML, empties the bitmap and resets the context's state.

A canvas is as sharp as its bitmap. As on the web, size the bitmap by the device pixel ratio, which is the window's `scale` (`(await app.inspect()).scale`), keep the CSS size, and draw under that scale (examples/canvas-live does, and follows the window to a screen of another scale):

```tsx
const dpr = (await app.inspect()).scale;
<canvas id="chart" width={600 * dpr} height={300 * dpr} style={{ width: 600, height: 300 }} />
ctx.setTransform(dpr, 0, 0, dpr, 0, 0); // then draw in CSS px
```

Gradients (`createLinearGradient`, `createRadialGradient`, `createConicGradient`) paint fills and strokes, and patterns (`createPattern`, all four repetitions, `setTransform`) fills, strokes and text; `imageSmoothingEnabled` and `imageSmoothingQuality` say how images and patterns sample, as on Chromium's CPU canvas: an image file drawn at half its size or less samples a smaller copy of itself whatever the quality, a canvas or `ImageBitmap` drawn smaller samples its mipmaps at `medium` and `high`, and `high` draws it larger by a cubic. Shadows (`shadowColor`, `shadowBlur`, `shadowOffsetX`/`Y`) and `filter` (`blur`, `brightness`, `contrast`, `drop-shadow`, `grayscale`, `hue-rotate`, `invert`, `opacity`, `saturate`, `sepia`) apply to fills, strokes, text and images, each drawn on its own first as HTML says. A `filter` length takes absolute units only (not `em` or viewport units), and `url()` filters nothing.

`globalCompositeOperation` takes all 26 modes, Porter-Duff and blend, for fills, strokes, text and images (not `putImageData` or `clearRect`); as in HTML, `copy`, `source-in`, `source-out`, `destination-in` and `destination-atop` also clear the bitmap outside what they draw.

`OffscreenCanvas` is a bitmap no element shows, drawn by the same rasterizer, with or without a running app: Tarve's native library draws it (with Bun on Android, in the activity's process, over the app's bridge), or @tarve/headless's runtime once loaded. `drawImage`, `createPattern` and `getImageData` take its pixels as they are when called, so drawing it onto itself every frame (a feedback trail) costs the same each frame; `putImageData` and a new `width` or `height` work as on a `<canvas>`. `transferToImageBitmap` hands its pixels to an `ImageBitmap` and leaves the canvas transparent, and `convertToBlob` encodes them; `close()` frees an `ImageBitmap` at once, and an unreachable `OffscreenCanvas` or `ImageBitmap` is freed by the garbage collector. An http(s) image URL drawn on an `OffscreenCanvas` loads through `loadImageSource` and its cache, as on a `<canvas>`: the calls from the one naming it wait until it is in, then draw in order (reads meanwhile see the bitmap without them), and once cached it draws at once. Where the runtime has no `fetch`, or once the load failed, it is an image not decoded and, as in HTML, draws nothing, with a warning; to draw image bytes you hold, draw `await createImageBitmap(blob)`.

Not supported: text takes a gradient's first stop, `colorSpace: "display-p3"` draws in sRGB, and `image-rendering` is not read (the bitmap is always filtered).

`bun run test:canvas` compares 91 drawings pixel by pixel with ones recorded from Chromium's canvas; where Chromium departs from the spec, Tarve follows the spec (see [Images](#images) for `createImageBitmap`). Example: `canvas-live`, a dashboard drawn every frame through `app.canvas(id)`.

## Lists and virtualization

`List` keeps all items mounted and is appropriate for normal collections.

`VirtualList` has three modes:

- **Fixed height:** use `itemHeight` for the smallest and simplest runtime path.
- **Measured variable height:** use `estimatedItemHeight`, a stable `id`, and `keyForItem`. Tarve measures rows natively and preserves a keyed scroll anchor as row heights change or items are prepended/reordered.
- **Externally windowed:** add `itemCount` and `windowStart` when the application owns a larger logical data set and passes only a mounted window.

Fixed-height example:

```tsx
<VirtualList
  items={rows}
  itemHeight={36}
  height={360}
  offset={offset}
  onScroll={(nextOffset) => {
    offset = nextOffset;
  }}
  renderItem={(row) => <Text>{row.label}</Text>}
/>
```

Variable-height example:

```tsx
<VirtualList
  id="messages"
  items={messages}
  estimatedItemHeight={52}
  height={420}
  offset={offset}
  keyForItem={(message) => message.id}
  alignment="bottom"
  followTail
  onScroll={(nextOffset) => {
    offset = nextOffset;
  }}
  renderItem={(message) => (
    <Text>{message.body}</Text>
  )}
/>
```

Variable lists retain measured heights by key and can keep a focused editor row alive while normal windowing moves it outside the visible range.

Native text search and copy operate on the mounted logical window. A retained editor row that is parked only to preserve focus is excluded from search, copy, accessibility, and tab order. For an externally windowed data set, search the full logical data set in the application/provider, call `scrollToItem` for the chosen result, and apply the native highlight after that row mounts.

### DataGrid columns

`DataGrid` is a virtualized grid with sort, filter and row selection. Columns opt into more, each controlled (the app keeps widths, order and values and passes them back); a grid whose columns ask for none of it renders as before, at the same cost:

- `resizable` (with a numeric `width`, `minWidth`, `maxWidth`): drag the header's end edge (an 8 px handle centred on it, which wins over a header drag), double-click it to fit the widest text of the header and the rows in view at the system's text size, or press Ctrl+Left/Right (Option on macOS) on the header for 10 px; `onColumnResize(key, width)`.
- `frozen: "start" | "end"` (with a numeric `width`): the column stays at that edge while the others scroll sideways. A grid with a frozen or resizable column scrolls sideways, its header sticky at the top.
- `reorderable`: drag the header onto another, or press Shift+Left/Right on it; `onColumnReorder(keys)` gets every key in the new order. Columns move among those frozen as they are.
- `editable` (`true` or `(row, index) => boolean`): F2, Enter, a double click or typing starts an edit (typing with that key's text); Escape cancels; Enter, Shift+Enter, Tab and Shift+Tab commit and move down, up, on and back. `validate(value, row, index)` returns a message to refuse a value (the edit stays open, the message shown under it; `undefined` or `""` takes the value; refused as focus leaves the field, by a press elsewhere or Tab, the edit ends as Escape ends it), `onCommit({ row, index, key, column, value })` takes the rest, `editValue` gives the value an edit starts from, and `editor(edit)` renders your own field (focus `edit.id`, call `edit.onChange`, `edit.commit(move)`, `edit.cancel()`). The row being edited stays mounted while scrolled out of view, the draft and focus kept (Escape there scrolls back to the cell); an edit whose row the app's rows or `filter` drop ends cancelled, focus going to the same column's cell in the nearest row left (the column's header when no row is). An editable grid is a WAI-ARIA grid: cells take focus one by one, the arrows, Home/End, Ctrl+Home/End (the first and last cell) and the page keys move between them and to the column headers, Shift extends a multiple selection, and cells of columns that do not edit are read-only to screen readers.

Resizes, moves, commits, refused values and cancels are announced to screen readers. The headers that take focus are one Tab stop with the rest of the grid. Right to left, the columns, the resize edge and the arrow keys mirror. The Go host has the same props (`Resizable`, `MinWidth`, `MaxWidth`, `Frozen`, `Reorderable`, `Editable`, `EditValue`, `Validate`, `Editor` on `DataGridColumn`; `onColumnResize`, `onColumnReorder`, `onCommit`).

```tsx
<DataGrid
  rows={people}
  rowKey={(person) => person.id}
  offset={offset}
  onScroll={(next) => { offset = next; }}
  onColumnResize={(key, width) => { widths[key] = width; }}
  onColumnReorder={(keys) => { order = keys; }}
  onCommit={({ row, column, value }) => { row[column] = value; }}
  columns={order.map((key) => ({ ...columns[key], width: widths[key] }))}
/>
```

## Native input and accessibility

`Input` and `TextArea` use native text editing over Parley, including caret placement, selection, clipboard operations, grapheme-aware deletion, IME composition, wrapping, and scrolling. Password input remains masked in rendering and accessibility output.

An editor that holds its own document (a code or rich text editor) draws it itself on two APIs. `textClient` on a `View` makes it a text client: typing, the IME's composition, editing keys (as commands with the platform's bindings), Copy/Cut/Paste and assistive technology's selection reach `onTextInput`, `onComposition` and `onTextCommand`, the IME's candidate window goes to the `caret` it reports, screen readers read its `value` and `selection` (a window of a large document, placed by `valueOffset` and `documentLength`) and magnifiers follow the characters of its `lines`; `app.commitComposition()` and `app.cancelComposition()` end the IME's composition. `layoutText(text, { style, runs, width })` lays a paragraph out as a `<Text>` would and answers its lines and baselines, `hitTest`, `caretRect`, `selectionRects`, `moveVisually` (right to left as it shows) and grapheme and word boundaries, in UTF-16 offsets; free a layout once done with it. Go has `tarve.LayoutText` and `tarve.TextClient`. `examples/editor-minimal` is a 100,000-line editor built on them alone; see [TEXT_EDITING.md](TEXT_EDITING.md#editors-the-app-draws-the-text-client-and-text-layout-apis).

`onLongPress` on a `Pressable` (or a `<div>`) fires when a press is held still for 500 ms, by touch or mouse; a press that travels more than 8 px is a drag or a scroll instead, and the release that ends a long press sends no `onClick`.

Any element takes `onPointerDown`, `onPointerUp`, `onPointerCancel` (the press ended without its release reaching the window, or the system took the touch), `onDoubleClick` and `onWheel`, and `onClick` gets the same event (a zero-argument `onClick` keeps working). The event (`ElementPointerEvent`) carries `x`/`y` in the element and `windowX`/`windowY` in the window, `button` (0 primary, 1 middle, 2 secondary, 3 back, 4 forward), `ctrlKey`/`altKey`/`shiftKey`/`metaKey`, `clickCount` (also `detail`), `pointerType` (`"mouse"`, `"touch"` or `"pen"`), `pressure` (0.5 for a pressed mouse button) and a pen's `tiltX`/`tiltY`/`twist` where the platform reports them (Windows pens), else 0. `clickCount` counts the presses of one button in a row on the same element within the system's double-click time and distance (Windows `GetDoubleClickTime` and `SM_CXDOUBLECLK`/`SM_CYDOUBLECLK`; on Linux the desktop's XSETTINGS `Net/DoubleClickTime`/`Net/DoubleClickDistance`, else GTK's 400 ms and 5 px; Android's `ViewConfiguration` double-tap timeout and slop; 500 ms and 4×4 px on macOS), a finger's taps within the double-tap slop (100 dp where the system has none) instead of the mouse's rectangle; a click from the keyboard or assistive technology has `clickCount` 0 and `pointerType` `""`. `onPointerDown`/`onPointerUp` run on every element with them under the pointer, innermost first, for any button; `onDoubleClick` follows the second click. `onWheel` gets `deltaX`/`deltaY` in px (positive right and down), and `event.preventDefault()` keeps every scroll area under the pointer from scrolling by that turn: a turn over an `onWheel` element waits for the app's answer, for at most 200 ms (then it scrolls as not prevented), and turns scroll in the order they came. Only elements with these handlers get their events.

```tsx
<Pressable onClick={(event) => select(item, event.shiftKey)} onDoubleClick={() => open(item)} />
<View onWheel={(event) => { if (event.ctrlKey) { event.preventDefault(); zoomBy(event.deltaY); } }} />
```

In `Input`, `TextArea` and selectable text (`userSelect: "text"` or `"all"`), a double click selects the word under the pointer (Unicode word boundaries; a word, a run of spaces or a punctuation mark), a triple click selects the paragraph (the line up to its line break), and dragging on from either press extends the selection by whole words or paragraphs. A password field selects its whole value.

A secondary click, the Menu key or Shift+F10 on an `Input` or `TextArea` opens its edit menu: Undo, Redo, Cut, Copy, Paste, Delete and Select All, each enabled when its shortcut would do something (history, a selection, text on the clipboard, not `readOnly`; a password copies nothing) and doing exactly what the shortcut does, with the same undo steps, `onChange` and clipboard. Selectable text gets Copy and Select All. A secondary click outside the selection moves the caret there first, as browsers do; from the keyboard the menu opens under the caret, and the arrows, Enter and Escape work it. On Windows it is the system's own popup menu, labelled in the system's language; elsewhere Tarve draws it, labelled in English. The element's `onContextMenu(event)` runs first, with `x`/`y` in the window, and `event.preventDefault()` keeps the built-in menu shut, so the app can show its own (`ContextMenu` does) or none. The Menu key and Shift+F10 reach `onContextMenu` of any focused element, at a text field's caret or the element's centre, so a menu can open from the keyboard; with nothing focused, they reach the text the page's selection ends in, under the selection's end. When no edit menu is asked for, the event goes to the nearest element with `onContextMenu` that takes input, from the deepest one under the pointer (or the focused one, or the one a screen reader acts on) out to those holding it, without leaving a portal or the open modal: a secondary click on a card's label, padding or buttons reaches the card. A text field, or text whose edit menu opens, keeps it. Only a menu that is asked for costs anything.

By touch (Android, a Windows touch screen, and the test renderer's `fireEvent.tap`/`longPress`/`touchDrag`), text selects as in Android's and iOS's fields and Chrome on Android. A long press on a word of an `Input`, a `TextArea` or selectable text selects the word (with Android's long-press haptic feedback), and moving on before lifting extends it by words; a tap places the caret. Two handles at the selection's ends, or one under a lone caret, drag them; dragged past a field's edge, the field scrolls on toward the finger. A floating toolbar next to the selection offers the edit menu's Cut, Copy, Paste and Select All, as far as they can run (a tap on the caret's handle shows or hides it, a long press shows it too). Handles and toolbar follow the selection as it scrolls or lays out again; the toolbar hides while a finger drags or scrolls; blur, typing or a mouse or pen ends them. The handles take no focus; screen readers get the toolbar's buttons. A mouse and a pen select as before. Nothing of it exists until a finger presses text.

### Drag and drop

- **In the app:** `draggable` with `onDragStart`/`onDragMove`/`onDragEnd`, and `onDragEnter`/`onDragLeave`/`onDrop` on drop targets.
- **From other apps:** `onDataDragEnter({ x, y, types, effects })`, `onDataDragOver({ x, y })`, `onDataDragLeave` and `onDataDrop({ x, y, effect, text, urls, paths, image })` on a `View` (any of them makes it a `dataDropTarget`; as in browsers, the topmost element under the pointer decides: the innermost target holding it in its layer gets them, and an overlay that is no target's, or an open modal, takes the drop from what is behind it) take text, URLs, files and images (`image` is straight `{ width, height, rgba }`) dragged in from a browser, an editor, Explorer or Finder. `dropEffect` (`copy` by default, `move`, `link`, or `none` to refuse) is what the system shows on the cursor and what a drop does; set it from `onDataDragEnter` to take only some `types`. `onFileDrop({ paths })` keeps taking files alone.
- **Out to other apps:** `app.startDrag(id, { text, urls, paths, image }, { dragImage, effects })` starts a system drag of element `id` while the button that pressed is held (call it from `onDragStart`; that in-app drag then ends, cancelled). The picture under the pointer is the element as it shows, or `dragImage`. It resolves when the drag ends with `{ effect }`, the effect the target took (`copy`, `move`, `link`, or `none`): on `move`, remove what was moved.
- **Auto-scroll:** during any drag (an element dragged in the app, a drag from another app, a text selection), the nearest scroll area scrolls while the pointer is within 20 px of its edge (a quarter of a small area), faster toward the edge, and faster still when a selection is dragged past it (outside the window too), as in Chrome; nothing behind an open modal scrolls. It stops when the drag ends or leaves; no frames run otherwise.

```tsx
<View dropEffect={accepts} onDataDragEnter={e => setAccepts(e.types.includes("urls") ? "link" : "none")}
  onDataDrop={e => addLinks(e.urls ?? [])} />
<Pressable id="photo" draggable onDragStart={() => app.startDrag("photo", { paths: [file], image: bytes })} />
```

Platforms: Windows (OLE: `CF_UNICODETEXT`, `UniformResourceLocatorW` and Firefox's `text/x-moz-url`, `CF_HDROP`, `PNG`/`CF_DIBV5`/`CF_DIB`, with the shell's drag images; a drag out runs `DoDragDrop` outside winit's callback, so windows keep drawing) and macOS (the content view's `NSDraggingDestination` and an `NSDraggingSession`; compile-checked, not run in CI). On Linux, drags from other apps bring files only on X11 (winit answers the XDND messages itself and reads `text/uri-list` alone, without exposing the offer) and nothing on Wayland (winit 0.30 has no `wl_data_device` drag and drop); dragging out needs the same XDND/`wl_data_device` messages winit keeps to itself, so `startDrag` resolves `{ effect: "none", supported: false }` there. In tests, `fireEvent.dragOver(el, data)`, `fireEvent.drop(el, data)` and `fireEvent.dragLeave(el)` (`@tarve/test`), `locator.dragOver`/`drop` and `renderer.dragLeave()` (`TestRenderer`), or `app.debug(systemDragInput("dragOver", point, data))` simulate a drag from another app, and the motion clock (`advance`, `advanceMotion`) drives auto-scroll. Go: `dataDropTarget`, `dropEffect` and the same handlers (`func(tarve.DataDropEvent)` …), `app.StartDrag(id, tarve.DragData{…}, tarve.DragOutOptions{…})` from a goroutine, and `tarve.SystemDragInput` for `app.Debug`.

Editors keep a native per-field undo/redo history (`Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z`) that coalesces continuous typing or deletion into word-sized steps and resets when a controlled value changes externally. `onSubmit(value)` fires on Enter for `Input`; `TextArea` submits on `Ctrl/Cmd+Enter`, or on Enter with `submitOnEnter` (Shift+Enter then inserts a newline). The caret blinks after activity and settles solid after 10 s idle, so a focused editor schedules no idle frames. When the clipboard holds no text, `Ctrl+V` delivers files or a bitmap to the focused element's `onPaste` as `{ kind: "files", files }` or `{ kind: "image", width, height, rgba }`.


Editors keep a native per-field undo/redo history (`Ctrl+Z`, `Ctrl+Y` / `Ctrl+Shift+Z`) that coalesces continuous typing or deletion into word-sized steps and resets when a controlled value changes externally. An `onChange` that sets the value later (after a timer or a network reply) can lose the letters typed meanwhile, as in React: set the value in `onChange` at once and do the slow work beside it.

Code reaches a field as script reaches an HTML `<input>`: `app.textField(id)` (or `textField(id)` from a handler) has `selectionStart`, `selectionEnd` and `selectionDirection` (read from native, `null` unless the field has focus), `setSelectionRange(start, end, direction?)`, `select()`, `setRangeText(text, start?, end?, selectMode?)` and `insertText(text)` (`execCommand("insertText")`). Offsets are UTF-16, as in JavaScript. A replacement is one undo step and fires `onChange` as a paste does (cut to `maxLength`; read-only fields keep their value); setting a selection focuses the field, as Tarve keeps one selection, the focused field's. `onSelectionChange({ start, end, direction })` reports each move of the caret or selection while the field has focus. The Go host has the same (`app.TextField(id)`, `onSelectionChange(TextSelection)`).

`inputMode` (`text numeric decimal tel email url search none`), `enterKeyHint` (`enter done go next previous search send`), `autoCapitalize`, `autoCorrect` and `spellCheck` set the soft keyboard: Android's input type and Enter action (the action key still sends Enter: `onKeyDown("Enter")`, `onSubmit`), and Windows' touch-keyboard input scope (`inputMode` only). `inputMode="none"` keeps Android's keyboard closed while a hardware keyboard types. A field without them keeps the keyboard it always had. On Linux, selecting text in a field or in selectable text sets the PRIMARY selection, and a middle click in a field pastes it at the pointer (X11, and Wayland through XWayland). `onSubmit(value)` fires on Enter for `Input`; `TextArea` submits on `Ctrl/Cmd+Enter`, or on Enter with `submitOnEnter` (Shift+Enter then inserts a newline). The caret blinks after activity and settles solid after 10 s idle, so a focused editor schedules no idle frames. When the clipboard holds no text, `Ctrl+V` delivers files or a bitmap to the focused element's `onPaste` as `{ kind: "files", files }` or `{ kind: "image", width, height, rgba }`.

### Forms and labels

Form controls are phrasing content, as in HTML: an `<input>`, `<textarea>`, `<select>`, `<button>`, `<meter>` or `<progress>` inside a `<p>`, a `<label>` or other text is laid out inline in the text's lines and wraps with it, and a `<label>` can sit in a paragraph. Clicking a `<label>` activates its control: it focuses a text field, toggles a checkbox or radio, clicks a button or opens a select's picker. The control is the one `htmlFor` names, else the first control inside the label; a disabled control does nothing, and a click on the control itself is the control's alone. Text written directly inside `<table>`, `<thead>`, `<tbody>`, `<tfoot>` or `<tr>` is moved before the table, as the HTML parser does. Signals work inside all of these: `Button`, `Link`, inline elements, labels, `<legend>`, `<caption>`, `<summary>` and table text update in place and keep their `whiteSpace` and `textTransform`.

```tsx
<p>
  Ship <input type="number" defaultValue={1} style={{ width: 48 }} /> copies by{" "}
  <label>express <input type="checkbox" /></label> to <select><option>Lisbon</option><option>Porto</option></select>.
</p>
```

### Keyboard focus

- `app.focus(id)` gives a node focus (ignored when it cannot take it) and scrolls its scroll ancestors to show it with room for its focus ring (`outlineWidth` + `outlineOffset`); `app.focus(id, { preventScroll: true })` leaves every scroll offset alone. `app.blur()` clears focus so typing reaches no field, and `app.blur(id)` does so only when `id` has it (`app.blur("search")`).
- Tab into an `Input` selects its whole text, as browsers do for `<input>`; a `TextArea` keeps the caret at the end. A press puts the caret where it lands and `app.focus` puts it at the end.
- `disabled` on a `View`, `Row`, `Column` or `<div>` (and `<fieldset disabled>`, but for its first `<legend>`) disables everything inside it: no presses, hover or keyboard activation, Tab skips it, screen readers read it disabled, and controls inside take their `disabled` style (the built-in dimming). `disableAutoDimming` keeps their own look so you can style it yourself; input stays off. Setting `disabled` back to `false` restores all of it. A focused control inside gets `onBlur` when its container is disabled.
- `inert` on any element (HTML `inert`) does the same for input, focus and hit testing (a press falls through to what is under it) and also hides the subtree from screen readers, find-in-page highlights and copied selections, without changing how it looks. A modal inside an inert or disabled element traps nothing.
- Popovers, menus, select popups and modals rendered inside a disabled or inert element count as inside it, though they are drawn above the window: they take no presses, hover or focus either.
- `onFocusEnter` / `onFocusLeave` on a `View`, `Row`, `Column`, `<div>` or `<fieldset>` fire when focus comes into or leaves its subtree, not when it moves between its descendants, with `{ target, relatedTarget }`: the node that took (enter) or lost (leave) focus and the node on the other side of the move (`null` when there is none). A move fires the old node's `onBlur`, then `onFocusLeave`, then `onFocusEnter`, then the new node's `onFocus`.
- A focusable view or surface with `onTypeAhead` hears the text typed on it (`{ query, target }`, as a collection does): a map's `+` and `-`. Without the handler its typing reaches no collection around it.
- Type-ahead (WAI-ARIA APG): in a `Select` (closed or open), an open `DropdownMenu`, `ContextMenu`, `Menubar` or `AppMenuBar` menu, a `TreeView`, a `DataGrid` and a `VirtualList` with `typeAheadLabel` and `itemFocusId`, typing while an item has focus moves to the next item whose name starts with what was typed. Characters typed less than 500 ms apart add up (a space too, once a string has started: "new y" finds "New York"), one character typed again and again cycles through the items it starts, case and diacritics do not count ("e" finds "Émile"), the search wraps, and disabled items are skipped. A virtualized list finds rows it has not mounted by their `typeAheadLabel` and scrolls them in before they take focus; a `DataGrid` matches its first column. Text fields and IME compositions keep their typing. Any container takes `onTypeAhead({ query, target })` for a collection of your own, with `typeAheadMatch(query, count, label, from)` to find the item; a list without it pays nothing.
- `TreeView` with `selectionMode="multiple"` (`selectedIds`, `onSelectionChange(ids)`) and `DataGrid` with `selectionMode="multiple"` select as desktop lists do: a click selects the item alone, Ctrl/Cmd+click toggles it, Shift+click and Shift with the arrows, Home, End and Page Up/Down select from the anchor to the item, Ctrl/Cmd+Space toggles the focused item and Ctrl/Cmd+A selects every item; each press or key reports the whole selection once. Screen readers read the collection as multiselectable and each item as selected or not. Single selection works as before.
- A press moves focus as a DOM `mousedown` does: to the deepest pressed node that can take it (a focusable surface inside a Pressable, or painted over one, else the Pressable), else nowhere. Clicking a `focusable={false}` button, a terminal pane or a field's neighbouring text now takes focus away from an `Input`, including one hidden behind another tab. Title bars (drag regions) leave focus alone, and so does any node with `keepFocus` (an editor toolbar: `<Pressable focusable={false} keepFocus onClick={bold}>`), like `preventDefault()` on `mousedown`. Select options and other popups inside a focusable trigger keep the trigger focused; a press on a Combobox popup keeps focus in its search field, and choosing an option gives focus back to its trigger.
- `Input`, `TextArea`, `Pressable`, `Surface` and views take `onFocus` and `onBlur`. On `Input`, `TextArea` and focusable views/surfaces, `onEscape` means "Escape while I have focus" (the field keeps focus; the topmost overlay's `onEscape` does not run) and `onKeyDown(key)` reports each named key (Enter, Escape, Tab, arrows, Backspace…) after Tarve handled it; typed text goes to `onChange`. A `Pressable`'s `onEscape`/`onKeyDown` keep their meaning (overlay close, role keys).
- `focusable` on a `Surface`, `View`, `Row`, `Column`, `Scroll` or `VirtualList` makes it a focus target: it takes focus from a press, Tab and `app.focus`, without click activation (Enter and Space are no clicks) and without a default focus ring (style `focus`/`focusVisible` to draw one). Keys still reach `keyboardEvents` and `onKeyDown`; a click still reaches an enclosing `Pressable`'s `onClick`; `autoFocus` focuses it when it appears. `<Surface id="terminal" focusable onKeyDown={send} />`. Without `focusable`, a view's `onEscape` is an overlay's close (the topmost one runs on Escape).
- Keys scroll as in a browser. With focus on a scroll area, on a node inside one that leaves the key alone, or on nothing (then the area under the pointer, or where it left the window, else around the node that last had focus, or its nearest remaining ancestor once that node is gone), the arrows scroll the nearest `Scroll`/`VirtualList` a line (40 px times the system text size), Page Up/Down and Space/Shift+Space a page (the viewport less a small overlap), and Home/End and Ctrl/Cmd+Home/End to its start or end. Vertical keys ease like a wheel notch, at once when the system asks for reduced motion; a `VirtualList`'s offset comes back through `onScroll` as with the wheel, and End follows a variable list to its last row as its rows measure taller than the estimate. An area keeps the keys until it has reached its edge; a key pressed once it is there moves the area around it. Controls keep their keys: fields move the caret (a `TextArea` moves it a page on Page Up/Down, scrolling with it, and to the start or end of its text on Ctrl/Cmd+Home/End), sliders step on the arrows and a tenth of their range (at least a step) on Page Up/Down, tabs, radio groups, selects and grids rove, buttons take Enter and Space, links take Enter (Space scrolls), and a focusable box with `onKeyDown` keeps every key, as a DOM `keydown` calling `preventDefault` does. Keys a control leaves (Space on a slider) scroll. A key with an `app.registerHotkey` hotkey runs the hotkey instead of any of this.

On Windows, Tarve projects the native tree through AccessKit/UI Automation with roles, names, values, states, actions, focus, text ranges, selection, scroll ranges, live regions, and field relationships. On Linux, the same AccessKit tree is exposed over AT-SPI (D-Bus) for screen readers such as Orca; it activates only when an assistive technology connects.

## Desktop APIs

`createApp` returns an `AppHandle` with lifecycle and desktop integration methods.

```tsx
const app = createApp(App);

const unregisterSave = app.registerHotkey("Ctrl+S", () => {
  saveProject();
});

const file = await app.openFileDialog({
  title: "Open project",
  filters: [{ name: "JSON", extensions: ["json"] }]
});

const files = await app.openFilesDialog();
const folder = await app.openFolderDialog();
const target = await app.saveFileDialog({
  fileName: "report.json"
});

unregisterSave();
```

Hotkeys fire only while a window of the app has focus (system-wide hotkeys are [global hotkeys](#global-hotkeys)), and not for a key the focused text field takes. A key that runs a hotkey does nothing else (a `"Space"` hotkey does not also scroll or click), as `preventDefault` on a browser's keydown.

- **Keyboard layouts:** a hotkey matches the key the active layout types first, then the US key at the same place, as GTK and Qt do. On a Russian layout `Ctrl+С` runs a `"Ctrl+С"` hotkey if one is registered, else `"Ctrl+C"`; `Ctrl+Б` runs `"Ctrl+,"`. On a non-Latin layout, a letter key that types punctuation means its US key: Hebrew's `/` on Q runs `"Ctrl+Q"`. Latin layouts keep their own keys: AZERTY's `,` on M is `"Ctrl+,"`. A character typed through AltGr is its own key, so German AltGr+M (`µ`) never runs an `"M"` hotkey. Linux does not report the active layout, so there the US key is used only for letters of a non-Latin script, not for punctuation.
- **Modals:** while a `Modal`, `AlertDialog`, modal `Sheet` or `CommandPalette` is open, hotkeys wait for it to close. The modal's fields keep their editing keys, and Escape still closes it, even with an `"Escape"` hotkey registered, unless that hotkey runs while a modal is open. Pass `{ whileModal: true }` for a hotkey that must also run then, such as the one that toggles a palette:

```tsx
app.registerHotkey("Ctrl+K", () => { paletteOpen = !paletteOpen; }, { whileModal: true });
```

In Go: `app.RegisterHotkey("Ctrl+K", toggle, tarve.HotkeyOptions{WhileModal: true})`.

### Global hotkeys

`app.registerGlobalHotkey` runs a handler system-wide: whichever app has focus, and while the app's windows are hidden (a tray app with `closeBehavior: "hide"` or `headless`). It resolves once the system answers, with whether the hotkey holds its keys:

```tsx
const result = await app.registerGlobalHotkey("Ctrl+Alt+K", () => togglePalette(), { description: "Show the palette" });
if (!result.registered) console.warn(`Ctrl+Alt+K: ${result.code}: ${result.error}`);

await app.unregisterGlobalHotkey("Ctrl+Alt+K");
await app.unregisterAllGlobalHotkeys();
```

The result is `{ accelerator, supported, registered, code?, error?, trigger? }`. `code` says why a hotkey is not registered: `conflict` (another app holds the keys, or this app registered the same accelerator, or one meaning the same keys, already: a second registration never replaces the first), `unsupported` (`supported: false`: macOS, Android, a Linux session without a display, a Wayland desktop whose portal has no GlobalShortcuts), `denied` (turned down in the Wayland dialog), `invalid` (no key of this keyboard types it) or `failed`. A malformed accelerator rejects with a `TypeError`. A press runs the handler once, however long the keys are held; a handler that throws reaches `onError` with `source: "hotkey"`.

| Platform | Registered through | Notes |
| --- | --- | --- |
| Windows | `RegisterHotKey` on a thread of its own | `MOD_NOREPEAT`; keys another app registered are a `conflict`. |
| Linux X11 | `XGrabKey` on the root window of every screen | Grabbed in every state of Caps Lock, Num Lock and Scroll Lock; a grab another client holds (`BadAccess`) in any of them is a `conflict`, and nothing stays grabbed. |
| Linux Wayland | The XDG desktop portal's GlobalShortcuts | The desktop shows a dialog where the user confirms the keys (`description` names the hotkey there), may pick others (`trigger` is what it bound, as the desktop names it) or turns it down (`denied`); it remembers the choice for the app's id (`appIdentity`). Each hotkey is a portal session of its own, closed on unregister; the desktop may bind other keys to it later, or close its session, which unregisters it. A portal that restarts takes its sessions along: their hotkeys are unregistered (registering them again asks the new portal), and a register whose dialog it was showing answers `failed`. The register waits for the user as long as the dialog is open, but an unregister never waits for it: unregistering a hotkey whose dialog is open answers its register with `failed`. Any other wait for the portal fails the call (`failed`) after 25 s, and the next register asks the portal again. Without the portal interface (wlroots compositors without a GlobalShortcuts backend, older desktops) every register is `unsupported`. |
| macOS, Android | — | `supported: false`, `code: "unsupported"`. macOS is not a shipped target. |

The accelerator is `registerHotkey`'s (`normalizeHotkey`), and its key is found as app hotkeys find theirs: the key the active layout types the character with, the US key at its place for a Latin letter on a non-Latin layout, and on a non-Latin layout the US key for punctuation and digits. A character on a key's Shift level adds Shift (`"Ctrl+?"` is Ctrl+Shift+/ on a US layout). A character no key types (`invalid`) or one typed only through AltGr is not a key. Two accelerators meaning the same keys (`"Ctrl+?"` and `"Ctrl+Shift+/"` on a US layout, `"Ctrl+Alt+L"` and `"Ctrl+Alt+Д"` with a Russian second layout, or two the Wayland desktop bound to the same keys) are one hotkey: the second is a `conflict`, already registered by this app. On X11 a hotkey follows changes of the keyboard mapping (`setxkbmap`, `xmodmap`): its key and modifiers are found again and grabbed anew, and one the new mapping has no key for holds none until a later change gives it one. On Windows the hotkey keeps the virtual key found when it was registered; on Wayland the desktop resolves the keys itself.

In Go: `result, err := app.RegisterGlobalHotkey("Ctrl+Alt+K", toggle, tarve.GlobalHotkeyOptions{Description: "Show the palette"})` returns the same `GlobalHotkeyResult` (`err` only for a malformed accelerator or a closed app); it waits for the system's answer, on Wayland for the user, so call it from a goroutine. `app.UnregisterGlobalHotkey(accelerator)` and `app.UnregisterAllGlobalHotkeys()`.

Other `AppHandle` APIs include `update`, `close`, `focus`, `scrollToItem`, event listeners, debug inspection, and deterministic screen capture.

### Window behaviour

```tsx
<Window title="Player" width={640} maxWidth={1920} maxHeight={1080} aspectRatio={16 / 9} zoomShortcuts>
```

- **Limits:** `maxWidth`/`maxHeight` cap the size the user can drag the window to, as `minWidth`/`minHeight` floor it; `aspectRatio` keeps client width over height while the user resizes (the window opens at `width` and the matching height). Windows and X11; Wayland has no protocol for a ratio, so it reports an `error` there (a main window with `aspectRatio` or `allWorkspaces` opens through XWayland on a Wayland session that has it, as `skipTaskbar` does).
- **State changes:** `app.onWindowChange(({ change, x, y }) => …)` hears `minimize`, `restore`, `maximize`, `unmaximize`, `show`, `hide` and `move` (outer top-left in screen px), whoever caused them. Native watches only while a listener is registered. Wayland tells a window neither that it is minimized nor where it is: there only `maximize`, `unmaximize`, `show` and `hide` come, and the app gets an `error` naming the rest. macOS and Android report none: the app gets an "unsupported" `error` as a listener registers.
- **Showing and hiding:** `app.show()` shows the window and restores it if minimized, activating it unless its `activation` says otherwise; `app.show({ activate: false })` (Go: `ShowWith(tarve.ShowOptions{Activate: &no})`) leaves the foreground where it is, so the app in use keeps the keyboard and a drag in progress in another window goes on. Windows does that; on macOS showing the window still makes it the key window, and on X11 restoring a minimized window asks the window manager to activate it. `app.activate()` also brings it to the front. A window hidden with `app.hide()` gives its renderer back; shown again by anyone (`app.show()`, or another program's `ShowWindow`), it builds it again and paints, and `app.hide()` hides it again.
- **Icon:** `app.setIcon(path)` changes the window's title-bar and taskbar icon (Windows, X11); `openWindow(view, { icon })` gives another window its own. Wayland and macOS show the app's icon on every window: there `setIcon`, and an `openWindow` icon other than the first window's, report an `error`.
- **Child, modal and popup windows:** `app.openWindow(view, { child: true })` opens a window owned by the first one (above it, minimized and closed with it); `{ modal: true }` also blocks the owner's pointer and keyboard input until it closes (Windows disables the owner; a click there brings the modal forward). `{ popup: { anchor: "tray" } }` or `{ popup: { anchor: { x, y, width?, height?, physical? } } }` opens a frameless, topmost window without a taskbar button below the anchor (or above it where there is no room), inside the work area (on X11 the part of the monitor inside `_NET_WORKAREA`), and closes it as it loses the focus. On Linux the tray anchor is where the tray host last said the icon was clicked (StatusNotifierItem gives no icon position), else the pointer: a tray popup opened later without a click (from a shortcut, say) appears at that last click point, which stays there after the panel moves, until the next click. Wayland cannot set an owner or place a popup: the window opens unowned where the compositor puts it, and the app gets an `error` (a modal still blocks its owner's input).
- **Click-through, capture protection, every workspace:** `clickThrough` lets the pointer through to what is below (Windows, X11, Wayland). `contentProtection` leaves the window out of screenshots and recordings on Windows (`SetWindowDisplayAffinity`); Linux has no such request for X11 or Wayland clients, so there it reports an `error`. `allWorkspaces` shows the window on every virtual desktop: sticky on X11, a tool window (no taskbar button or Alt+Tab entry) on Windows; Wayland reports an `error`.
- **Content zoom:** `zoom` (0.25–5) or `app.setZoom(z)` lays out and draws the content that much larger, as browser page zoom, without resizing the window; `zoomShortcuts` adds Ctrl+=, Ctrl+- and Ctrl+0. `app.zoom()` and `app.onZoomChange` follow every change.
- **AppBars and the taskbar (Windows):** `app.appBar(edge, { size, overlap })` docks the window to a screen edge and reserves that space; `app.appBar(null)` gives it back. `app.onAppBarChange(({ change }) => …)` hears what the shell tells AppBars: `fullscreenOpen`/`fullscreenClose` (a full-screen app opened or closed), `taskbarState` (auto-hide changed), `position` (the taskbar or another AppBar moved; a docked bar has docked again by then), `arrangeStart`/`arrangeEnd` (cascade, tile or minimize all). The shell tells only AppBars, so while a listener is registered a window that is not docked registers as one that reserves no space, let go as the last listener goes or the window closes; with `appBar(null)` such a bar gives its space back and stays registered. Without Explorer's taskbar (an app started before it, Explorer restarting) an `error` says so and the window registers once the taskbar starts. `await app.taskbarState()` reads Explorer's taskbar `{ autoHide, alwaysOnTop }` and `app.setTaskbarState({ autoHide })` sets it and answers the state read back (nothing is set when it already is so). Explorer takes 90–500 ms to answer while busy, so these run on a native thread of their own, never the window's or the app's, and change no window's z-order. Every one of them reaches Explorer's taskbar even when the app hosts a `Shell_TrayWnd` of its own (a taskbar replacement); without Explorer, `taskbarState` answers an `error`, never the state of the app's own tray. Since Windows 7 the taskbar is always on top: Explorer reports `alwaysOnTop: false` and ignores setting it. Elsewhere `taskbarState` answers `{ supported: false }`.

macOS is not a shipped target: there `aspectRatio`, `contentProtection`, `allWorkspaces`, `setIcon`, `onWindowChange` and child or modal owners report an "unsupported" `error`, and a tray popup has no anchor to open at; the maximum size, `clickThrough`, zoom, point popups and the modal input block use winit's portable calls. An Android window fills the screen: there `maxWidth`/`maxHeight`, `clickThrough`, `aspectRatio`, `contentProtection`, `allWorkspaces`, `setIcon` and `onWindowChange` report an "unsupported" `error`; zoom works.

In Go: Window props `maxWidth`, `maxHeight`, `aspectRatio`, `clickThrough`, `contentProtection`, `allWorkspaces`, `zoom` and `zoomShortcuts`; `app.OnWindowChange`, `app.SetIcon`, `app.SetZoom`, `app.Zoom` and `app.OnZoomChange`; `app.AppBar`, `app.OnAppBarChange`, and `app.TaskbarState()` and `app.SetTaskbarState(tarve.TaskbarStateChange{AutoHide: &on})`, which block until Explorer answers (call them from a goroutine). The Go host opens one window, so it has no child, modal or popup windows.

### Tray icons, popup menus and Edit menus

`app.tray(options)` shows a system tray icon; icons with different `id`s show side by side, and a call with an `id` already shown (default `"tray"`) replaces that icon in place. `onClick` and `onDoubleClick` take no argument; `onClickAt`, `onDoubleClickAt` (the same presses; each handler given runs) and `onRightClick` get `{ tray, x, y }`, the screen point in physical px where the system tells it, and `handle.rect()` resolves with the icon's screen rectangle to anchor a panel window to. The menu opens on a right click (or from the keyboard, at the icon) with the items it had then, so `onRightClick` is for what goes with it (closing a panel), not for changing that menu: Windows shows the items it had, and on Linux a menu whose items are added or removed while the host shows it is renumbered under the host, which can lose the click (changing a label or `checked` is safe):

```ts
const player = app.tray({
  id: "player", tooltip: "Player",
  onClickAt: async ({ x, y }) => { const { rect } = await player.rect(); showPanelNear(rect ?? { x, y, width: 0, height: 0 }); },
  onRightClick: () => hidePanel(),
  menu: [
    { id: "play", label: "Play", accelerator: "Space", onSelect: play },
    { type: "separator" },
    { type: "radio", id: "q-low", label: "Low quality", group: "quality", checked: quality === "low", onSelect: () => setQuality("low") },
    { type: "radio", id: "q-high", label: "High quality", group: "quality", checked: quality === "high", onSelect: () => setQuality("high") },
    { id: "more", label: "More", items: [{ id: "mute", label: "Mute", checked: muted, onSelect: toggleMute }, { id: "eq", label: "Equalizer", disabled: true }] },
    { role: "edit" },
  ],
});
```

`app.popupMenu(items, { x, y }?)` shows a context menu at a point of the window (logical px) or at the pointer and resolves with the id of the item chosen, after its `onSelect`, or `null` when it was dismissed. One asked for while another of the window is open rejects ("another popup menu is open in this window"), on every platform; one asked for from `onContextMenu` during a right press shows once the button is up, as Windows' context menus do. Linux rejects one while the window is hidden or minimized (it would be drawn there unseen), and hiding or minimizing the window closes an open one with `null`. One asked for from a tray click, a timer or another window brings its window forward first (Windows: the foreground; Linux: raised and focused, which a Wayland compositor may decline), so the keyboard reaches the menu and a click elsewhere closes it. Menu items are the same everywhere (`app.tray`, `app.menuBar`, `<AppMenuBar>`, `app.popupMenu`): items with `accelerator` text shown next to the label, checkbox items (`checked`), radio items (`type: "radio"` with a `group`; consecutive items of one group, the app keeps one `checked`), disabled items, separators and submenus (`items`). A role item runs on the focused text field as its shortcut does: `{ role: "undo" | "redo" | "cut" | "copy" | "paste" | "delete" | "selectAll" }` with the system's label and shortcut unless `label` or `accelerator` is given, or `{ role: "edit" }` for a whole Edit submenu of them. When the menu took the focus (a drawn menu bar's item, a tray menu that took the foreground) it acts on the field focus last left, with the selection that field had; `app.editAction(action)` does the same from a toolbar button. A tray menu's role items act on the app's first window (`createApp`'s), not on one `app.openWindow` opened. In labels `&` marks the access key (Windows, the Linux tray's dbusmenu `_`); write `&&` for a literal `&`. `onEvent` sees `{ type: "tray", action, tray, x, y }`, `{ type: "trayMenu", id, tray }` and the `popupMenu` answer.

| Platform | Tray icons | `rect()` | Popup menu | Native `menuBar` |
| --- | --- | --- | --- | --- |
| Windows | `Shell_NotifyIconW` (`NOTIFYICON_VERSION_4`), one shell icon per id; menus by `TrackPopupMenuEx` (radio items with a dot), from the keyboard (Win+B, then Shift+F10 or the Menu key) at the icon | `Shell_NotifyIconGetRect` | Windows' own popup menu (`TrackPopupMenuEx`), taking the foreground so a click outside closes it; localized Edit labels | Win32 menu (framed windows) |
| Linux (X11, Wayland) | one StatusNotifierItem with a dbusmenu per id (`ksni`; radio groups, shortcuts, `_` access keys). `onRightClick` is the host opening the menu, which hosts do on a right click when the icon has a menu; `onClickAt` carries the host's point | `supported: false`: StatusNotifierItem hosts never tell an item where its icon is (anchor to `onClickAt`'s point) | drawn in the window with the edit menu's look (submenus, keyboard, pointer, the wheel scrolling one taller than the window, mirrored in a right-to-left window), a menu of menu items to screen readers; `inspect().popupMenu` reports it | error (use the drawn bar) |
| macOS | `supported: false` (`onAvailability`) | `supported: false` | rejects: not supported | error |
| Android | `supported: false` | `supported: false` | rejects: not supported | error |

Go: `handle := app.TrayIcon(tarve.TrayOptions{ID, Icon, Tooltip, Menu, OnClick, OnDoubleClick func(), OnClickAt, OnDoubleClickAt, OnRightClick func(tarve.TrayPointer), OnMenu, OnAvailability})` with `handle.Update`, `Remove`, `Availability` and `Rect()` (`app.Tray(options)` shows one without a handle); `app.PopupMenu(items, &tarve.Point{X, Y})` (from a goroutine; `nil` opens at the pointer), `app.MenuBar(items, tarve.MenuBarOptions{Native: true})` (the native one; without `Native` it is drawn in the window, as `app.menuBar` draws it; accelerators are hotkeys, as in `app.menuBar`) and `app.EditAction("paste")`. `tarve.MenuBarItem` (also `tarve.TrayMenuItem` and `tarve.MenuItem`) takes `Accelerator`, `Radio` (the group), `Role`, `Checked`, `Disabled`, `Separator` and `Items`.

### Clipboard

`app.clipboard` (also exported as `clipboard`) reads and writes the system clipboard. Each write replaces what the clipboard held, each read resolves `undefined` when the clipboard holds none of that kind, and a call rejects when the clipboard cannot be reached or the platform cannot do it.

```ts
await app.clipboard.writeHtml("<b>Total</b>: 42", { text: "Total: 42" });
await app.clipboard.writeImage({ width, height, rgba }); // or PNG/JPEG/WebP bytes
await app.clipboard.writeFiles(["C:\\reports\\q3.pdf"]);
await app.clipboard.writeText(token, { sensitive: true });
const files = await app.clipboard.readFiles(); // string[] | undefined
const stop = app.clipboard.onChange(change => {
  if (!change.supported) console.warn(change.error);
});
```

| | Windows | Linux X11 | Linux Wayland | macOS, Android |
| --- | --- | --- | --- | --- |
| `readText` / `writeText` | `CF_UNICODETEXT` | `UTF8_STRING` | through XWayland | yes |
| `readHtml` / `writeHtml` | `CF_HTML` (the fragment, without its header), with `text` as `CF_UNICODETEXT` | `text/html`, with `text` | through XWayland | rejects: unsupported |
| `readImage` / `writeImage` | PNG and `CF_DIBV5` (reads PNG, else the bitmap) | `image/png` | through XWayland | rejects: unsupported |
| `readFiles` / `writeFiles` | `CF_HDROP` | `text/uri-list` and `x-special/gnome-copied-files` | through XWayland | rejects: unsupported |
| `{ sensitive: true }` | `ExcludeClipboardContentFromMonitorProcessing`, and `CanIncludeInClipboardHistory` and `CanUploadToCloudClipboard` set to 0 | `x-kde-passwordManagerHint: secret` | through XWayland | rejects: unsupported |
| `onChange` | `AddClipboardFormatListener` | XFixes selection notifications on `CLIPBOARD` | XFixes through XWayland | `{ supported: false }` |

A read image is `{ width, height, rgba }` with straight (not premultiplied) RGBA rows; `writeImage` takes the same or encoded bytes. `writeFiles` rejects a path that does not exist. `writeHtml` without `text` leaves no plain text on the clipboard, so apps that cannot paste HTML paste nothing. A sensitive write stays out of Windows' clipboard history (Win+V), its cloud sync and clipboard monitors, and out of Klipper and other Linux clipboard managers that honour KDE's hint.

`onChange` calls its listener each time the clipboard's content changes, by a copy in any app, this one included; it returns the function that removes the listener. Native watches only while a listener is added, on a thread of its own, so an app that does not listen pays nothing. On Wayland it sees the changes the compositor mirrors from the Wayland clipboard to XWayland's (when it does so depends on the compositor); without XWayland, or on macOS and Android, the listener gets `{ supported: false, error }` once and is removed, and a later `onChange` tries again; so do all listeners when watching stops (its X11 connection broke). Each `onChange` call adds a listener, the same function twice too, as Go's `OnChange`. Reads and writes run on a clipboard thread of their own, in order, so an X11 owner that is slow to answer never holds up the window. On Windows that thread lasts while requests wait. On X11 the app serves what it wrote, so after a write the thread keeps the clipboard: what the app wrote stays pasteable while it runs, a sensitive write too, and when the app closes (its window closed, `close()`, a first stop signal or a native error) it goes to the clipboard manager, a sensitive write excepted, so it outlives the app where a clipboard manager runs and is gone where none does. A process that ends without closing (`process.exit`, `os.Exit`, a second signal, a kill) hands nothing over, as any X11 app. Another X11 app pastes what the app wrote however large, in `INCR` pieces past the server's request size; one that takes no piece for 5 seconds gets no more.

Reads take what a paste into a field takes and reject past it: an image of at most 16384 pixels a side and 64 MiB of RGBA (checked before it is decoded), at most 4096 files, and on X11 at most 64 MiB from the app that copied. A file list on Linux is `file://` URIs: `file://localhost/` is local, a URI naming another host is left out, and a path that is not valid Unicode (which a string cannot hold) makes `readFiles` reject.

Go apps use `app.Clipboard()`: `ReadText`, `WriteText`, `ReadHTML`, `WriteHTML(html, text)`, `ReadImage`, `WriteImage`, `WriteEncodedImage`, `ReadFiles`, `WriteFiles`, each taking `tarve.ClipboardOptions{Sensitive: true}`, and `OnChange(func(tarve.ClipboardChange))`, which returns its remover. They block until native answers, so call them off the app's goroutine where that matters, and `OnChange` on it.

### Notifications

`app.notify` shows a system notification with the same call and behavior on every platform. No tray icon is needed:

```ts
app.notify({ title: "Export finished", body: "report.pdf is ready", onClick: () => openReport() });
```

| Platform | Shown through | Notes |
| --- | --- | --- |
| Windows | a toast (`ToastNotificationManager`) | under `appIdentity` (or package.json `tarve.appId`); without one, the app runs under `Tarve.<file name>.<hash>`, made from its executable (and its script under `bun`/`node`/`tjs`), which Tarve registers for the current user with the app's name; the window title plays no part, so renaming the window keeps the id and two apps of the same title do not share one |
| Linux | `org.freedesktop.Notifications` | any notification daemon (GNOME, KDE, dunst, mako…) |
| Android | the notification shade (`dev.tarve.TarveNotifications`) | asks for `POST_NOTIFICATIONS` the first time on Android 13+; notifications sent while the prompt is open show once it is allowed and are dropped if the user denies it |

Clicking a notification brings the window forward and runs that notification's `onClick` (each notification keeps its own). If the user turned the app's notifications off, nothing shows and no error is raised, the same on every platform. On Windows, a toast that cannot be shown falls back to the tray balloon when `app.tray` is active. Go apps call `app.Notify(title, body, onClick)`, or `app.NotifyWith(tarve.NotifyOptions{...})` for the options below, which returns `tarve.NotifyResult` and panics on options `app.notify` throws on. On Android the small icon is a white bell; set package.json `tarve.android.notificationIcon` to a white-on-transparent PNG to replace it.

```ts
app.notify({ title: "Ana", body: "See you at 8", id: "msg-41", image: "C:\\app\\avatars\\ana.png", silent: true, tag: "chat-ana", args: "chat=ana" });
app.onNotificationClick(({ id, args }) => openChat(args));
```

| Option | Windows | Linux | Android |
| --- | --- | --- | --- |
| `image` (absolute path) | the toast's app logo | the `image-path` hint | not shown |
| `silent` | `<audio silent>` | the `suppress-sound` hint | not applied |
| `tag` | replaces the toast with the same tag (and `group`) | replaces the notification of the same tag still shown (`replaces_id`; the app shows its notifications in order on one connection, so one right after another replaces it too); once the server closed it, the next one is new | not applied |
| `group` | the toast group the tag is unique in | not applied (servers group by app) | not applied |
| `args` | comes back with the click, also after a restart | comes back with the click while the app runs | not applied |

`app.onNotificationClick(listener)` runs for every click after the notification's `onClick`, with its `id` and `args`. **Clicks after the app exited:** on Windows the app's AppUserModelID gets a COM activator (`CustomActivator`, HKCU) whose command is the app's own command line (the executable, plus the script under `bun`/`node`/`tjs`) with `--tarve-notification-activated` (COM adds `-Embedding`; the started app sees both in its arguments); a click on a toast left by an earlier run starts the app that way, and that run's `onNotificationClick` gets the toast's `id` and `args` (register the listener right after `createApp`; COM starts it in `C:\Windows\System32`, so it must not depend on the working directory: a `.tsx` entry run by `bun` needs its `@jsxImportSource` pragma, since `tsconfig.json` is not found from there). While the app runs, clicks on toasts of earlier runs reach the running app once it has shown a notification itself; before that, Windows starts a second process (with `requestSingleInstance`, that one hands its arguments to the first and the click's `id`/`args` are not delivered). An activator another program registered under the same id (an installed copy, while the app runs from source with the same `appIdentity`) is kept while that program exists: the run reports it as an error event once, and its toasts' clicks after it exits start the installed copy. The Windows installer (`tarve package --format setup`) removes the activator, the app's AppUserModelID entry and its jump list on uninstall; a run from source leaves its entries under `HKCU\Software\Classes\CLSID` and `...\AppUserModelId` (they point at the script; delete them by hand when done). If the activator cannot be registered, the toast still shows and its click reaches the app while it runs (reported once). On Linux, notification servers send `ActionInvoked` only to the D-Bus connection that showed the notification, so a click after the app exited is not delivered (the server only closes the notification). Android already opens the app for a tap and raises the click with its `id`. Go: `app.OnNotificationClick(func(tarve.NotificationClick))`.

### Taskbar button

```ts
app.setTaskbarProgress(0.4);                          // 40 %; { state: "paused" | "error" | "indeterminate" }
app.setTaskbarProgress(null);                         // removes it
app.setBadge(3, { description: "3 unread messages" }); // null or 0 removes it
app.requestAttention();                               // "critical" (default) or "informational"; null stops
```

| | Windows | Linux | macOS, Android, browser |
| --- | --- | --- | --- |
| `setTaskbarProgress` | `ITaskbarList3` (normal, indeterminate, error, paused) | Unity LauncherEntry `progress` (KDE Plasma, Dash to Dock/Panel, Plank); one bar kind: `error` and `paused` show as normal, `indeterminate` shows none | unsupported |
| `setBadge` | an overlay icon with the count (`99+` past 99); `description` is what screen readers read | LauncherEntry `count` | unsupported |
| `requestAttention` | `FlashWindowEx`: `informational` flashes the taskbar button, `critical` the title bar too, until the window is focused | X11 urgency hint; Wayland xdg-activation request | unsupported |

Each returns `{ supported }`: `false` on macOS, Android and the browser, where nothing happens. The state belongs to the window the handle is for (`app.openWindow` windows have their own) and comes back when Explorer restarts. On Linux the LauncherEntry names the app's desktop entry, so the app needs `appIdentity` (its `id` is the `.desktop` file name, as `tarve package` writes it); without it the calls raise an error event. Docks that do not read LauncherEntry (GNOME's own dash) show nothing. `requestAttention` does nothing while the window is the active one. Go: `app.SetTaskbarProgress(v, tarve.ProgressPaused)`, `app.ClearTaskbarProgress()`, `app.SetBadge(n, description)`, `app.RequestAttention(tarve.AttentionCritical)`.

### Jump lists and thumbnail buttons

```ts
const { removed } = await app.setJumpList({
  tasks: [{ title: "New window", args: ["--new-window"] }, { separator: true }, { title: "Settings", args: ["--settings"] }],
  categories: [{ title: "Projects", items: projects.map(p => ({ title: p.name, args: ["--open", p.path] })) }],
  recent: true,                                       // the shell's recent documents (frequent: true too)
});
app.setThumbnailButtons([
  { id: "prev", tooltip: "Previous", icon: "prev.png" },
  { id: "play", tooltip: "Play", icon: "play.png", onClick: () => player.toggle() },
]);
app.onThumbnailButton(id => console.log("clicked", id));
```

| | Windows | Linux | macOS, Android, headless |
| --- | --- | --- | --- |
| `setJumpList` | `ICustomDestinationList`: the right-click menu of the taskbar button and Start entry; each item starts the app (its executable, plus the script under `bun`/`node`, `run` and the script under `tjs`) with its `args` | `{ supported: false }`: declare tasks in package.json `tarve.jumpList.tasks` instead; `tarve package` writes them as the desktop entry's actions (deb, tar) | `{ supported: false }` |
| `setThumbnailButtons` | `ITaskbarList3` thumbnail toolbar, up to 7 buttons | `{ supported: false }` | `{ supported: false }` |

**Jump lists.** The list belongs to the app's AppUserModelID (any of its windows may set it), stays after the app exits until replaced (`null` removes it), and the Windows installer removes it on uninstall. Lists set without waiting for each other are written in the order they were set, so the last one stays. Items start a new process with the args in `process.argv` (with `requestSingleInstance`, it hands them to the running one). Custom categories show while Windows' "Show recently opened items in Start, Jump Lists and File Explorer" setting is on; with it off Windows hides every category, so the list is written with the tasks only and the result has `categoriesHidden: true`. The user can remove a category item: the next `setJumpList` leaves it out and lists it in `removed` (keep it out from then on). `recent`/`frequent` show the documents Windows recorded for the app (files opened through its file types or the file dialogs).

```json
{ "tarve": { "jumpList": { "tasks": [{ "title": "New window", "args": ["--new-window"] }] } } }
```

On Linux these become `Actions=` with a `[Desktop Action taskN]` group each in the `.desktop` file of `tarve package --format deb` and `--format tar` (Tarve builds no rpm or AppImage); launchers and docks that read desktop actions (GNOME, KDE, Plank) show them on right-click.

**Thumbnail buttons.** A click runs the button's `onClick`, then the `onThumbnailButton` listeners. Buttons may change any time, their number included (`[]` removes them); `disabled`, `hidden`, `dismissOnClick` (closes the thumbnail) and `noBackground` set their look, `icon` is a PNG/JPEG/WebP/ICO path or data URL drawn at the small icon size. They are added again when Explorer restarts. The call returns `{ supported }`, `false` off Windows where nothing is sent. Go: `app.SetJumpList(&tarve.JumpList{...})` (blocks for the answer: call it from a goroutine), `app.SetThumbnailButtons([]tarve.ThumbnailButton{...})`, `app.OnThumbnailButton(func(id string))`.

### Message boxes

```ts
const { button, checked } = await app.messageBox({
  title: "Unsaved changes", message: "Save the changes to report.md?", detail: "They are lost otherwise.",
  buttons: ["Save", "Don't save", "Cancel"], defaultId: 0, cancelId: 2, kind: "warning",
  checkbox: { label: "Don't ask again" },
});
```

A native message box modal to the window. `button` is the index of the button pressed; Escape or the close button answers `cancelId` (-1 without one). `kind` picks the icon (`none`, `info`, `warning`, `error`, `question`); `title` defaults to the app's name.

- **Windows:** a task dialog (`TaskDialogIndirect`): `message` is its main instruction, `detail` the text under it, the checkbox its verification checkbox. It runs on a thread of its own, so while it is open the app's other windows keep drawing, animating and taking input, and the app's commands keep applying; boxes over different windows are answered independently, and a second box over the same window opens once the first is answered. Boxes still open when the app exits are closed (answered as dismissed). ComCtl32 v6 is loaded under an activation context at the first message box, so it works from `bun.exe`, `node.exe` and `tjs.exe`, which have no v6 manifest.
- **Linux:** zenity (installed with GNOME and most desktops; without it the call rejects saying so), attached to the window on X11 by zenity before 4 (`--attach`, which zenity 4 ignores; on Wayland it is a separate window) and closed when the app exits. Texts show as written. The default button is zenity's OK button and the cancel button its Cancel one, the other buttons follow as extra buttons; for a `question` without `cancelId` every button is shown in order. With a checkbox the box is a zenity check list: its state comes back with the default button, other buttons answer the checkbox's initial state; a check list always has a Cancel button, which is the app's `cancelId` button, else its last button other than the default (a one-button box keeps zenity's Cancel, which answers as a dismissal). zenity's exit status answers: what it prints on stderr (GTK warnings, notes on ignored options) is not an error; an exit other than OK, a button, a dismissal or a timeout rejects with its status and stderr.
- **macOS, Android, headless:** nothing is shown; it resolves `{ supported: false, button: cancelId ?? -1 }`.

Go: `app.MessageBox(tarve.MessageBoxOptions{...})` blocks until answered: call it from a goroutine.

`app.checkPermissions(names)` and `app.requestPermissions(names)` handle runtime permissions (see [Android](#android)); on Windows and Linux they report every name as `"granted"`.

`Window.onCloseRequest` can cancel a user-initiated close with `event.preventDefault()`. `Window.position` accepts centered/edge/corner presets or explicit logical desktop coordinates.

**Quitting.** `app.quit()` asks the app to quit, as a menu's Quit does: every `app.onQuitRequest(request => …)` handler runs, and unless one calls `request.preventDefault()` (to ask about unsaved work and quit later) or throws, the app and all its windows close and `quit()` returns `true`. `request.reason` says what asked: `"app"` (`quit()`), `"signal"` (Ctrl+C, SIGTERM) or `"relaunch"`. An app that already closes (after `app.close()`, or a quit under way) or has closed quits without asking, and `quit()` returns `true`. This is the app's quit, apart from a window's close: closing a window asks its `onCloseRequest`, and `app.close()` closes without asking either. A window opened with `openWindow` quits the whole app through the same handlers.

**Running with no window.** With `createApp(view, { keepRunning: true })` (Windows and Linux; tray apps), closing the window (its close button, `app.close()`) leaves the app running, and the windows `openWindow` opened stay open. The window goes away with its GPU renderer and draws nothing: Windows and X11 hide it (the tray, media session and menu bar keep the window they belong to), Wayland, which cannot hide a window, destroys it. `app.show()` or `app.activate()` (a tray click) opens it again as it was, with every update made meanwhile (on Wayland made anew at the size, and maximized or full screen, as it closed). `app.onLastWindowClosed(listener)` hears the last open window close; from then on the app runs until `app.quit()`, a stop signal or the session's end. On macOS and Android `keepRunning` is reported as unsupported (an `error` event) and closing the window quits. Unlike `closeBehavior: "hide"`, which turns the close button into a hide, a closed window counts as closed.

**The session's end.** `app.onSessionEnd(event => …)` (Windows and Linux) hears the OS end the session: on Windows a logoff (`event.reason` `"logoff"`), a shutdown or reboot (`"shutdown"`), or an installer's Restart Manager closing the app (`"close"`), through the window's WM_ENDSESSION; on Linux a shutdown or reboot, through logind's `PrepareForShutdown` under a delay inhibitor taken while a handler is registered (`systemd-inhibit --list` shows it). The session waits until every handler, and the promise it returns, settled, for at most 4 s on Windows (Windows reports an app that has not answered within 5 s, and ends one with no visible window) and logind's `InhibitDelayMaxSec` on Linux (5 s by default), then the app quits without asking `onQuitRequest`; a handler still saving when the hold runs out sees `event.expired` turn `true` (the session goes on ending, and the app quits under it; the app may not hear it as Windows ends the process). Save there; native requests the handlers make meanwhile (`secureStore()`, `layoutAsync()`) are answered while the session waits. On Windows the hold serves only what the app sends: input that came before it (keys, clicks) waits for the hold's end, so the app's commands take effect ahead of it. A Linux logout is not a logind event: with logind's `KillUserProcesses=yes` the session's processes get SIGTERM, which reaches `onQuitRequest` as a `"signal"` request (a handler that keeps the app holds the logout until systemd's stop timeout, 90 s by default, then the app is killed); with `KillUserProcesses=no`, most distributions' default, nothing is sent and the app loses its display as the session ends. On macOS and Android registering a handler reports an error.

**Relaunching.** `app.relaunch({ cleanup })` (Windows and Linux) quits the app (`onQuitRequest` with `reason: "relaunch"` may keep it, and then it returns `false`), and once the app closed, its plugins cleaned up and `cleanup` settled, starts the program again with the arguments it was started with, from the directory it was started in: the same `bun app.tsx --flag`, `node`, `tjs` or built executable, on its own (out of the process group and job, with no stdio; on Windows it shares the console, or gets a hidden one where the app has none). Then the process exits (0; 1, reported to `onError`, when the program could not start), open handles and all, so one instance runs; the single-instance lock is released first, so the new process becomes the first instance (with `holdUntilExit` it stays held, and the new process becomes the first instance once this one exited). `app.closed` settles once the program started again, so an app that exits on it (`await app.closed; process.exit(0)`) leaves the new one running; a plugin's `onClosed` listener or a `cleanup` that awaits `app.closed` waits forever then. A `cleanup` that throws or rejects is reported to `onError` and the program starts again all the same. A stop signal (Ctrl+C, SIGTERM) during the relaunch lets `cleanup` finish, then the process exits as the signal says and nothing starts; one that quit the app before it makes `relaunch()` return `false`, and `cleanup` runs all the same before the process exits as the signal says; an app that ended with an error meanwhile (reported to `onError`) runs `cleanup` and exits with 1, nothing started. On Linux a program whose file is gone (`go run`'s temporary build) starts again as itself, through /proc/self/exe; one an update replaced starts as the new file. Under `tarve run` and `tarve dev` the CLI starts the app again instead, in the same terminal (on Node.js its temporary build goes with the CLI), and a stop signal during the relaunch ends the CLI too; the app is the CLI's also through a node shim between them (Volta's, Scoop's), and a Tarve app the app starts relaunches on its own. On macOS and Android it throws before anything quits.

Ctrl+C, SIGINT and SIGTERM (on Windows the console's Ctrl+C, Ctrl+Break and close) quit the app as `app.quit()` does: `onQuitRequest` can keep it running, `onCloseRequest` is not asked. Once it quit, `app.closed` resolves and plugins' `onClosed` cleanup runs, then the process exits with 128 + the signal's number (130 for Ctrl+C), under `tarve dev` too. A second signal exits at once, also after a handler kept the app; one within 100 ms of the first is a copy of it (a signal sent to the whole process group that npm or `tarve run` also passes on), not a second. An app that listens to the signal itself (`process.on("SIGINT", …)`) is still asked to quit, but its listener decides when the process exits, as in Node.js: work after `await app.closed` needs such a listener, or belongs in a plugin's `onClosed`. This works the same on Bun, Node.js and txiki.js, and in Go apps while `app.Run()` runs. `tarve run` and `tarve dev` leave Ctrl+C to the app, which gets it from the terminal too, pass SIGTERM on, and never kill the app themselves. A built Windows executable has no console, so no signal reaches it: `taskkill` without `/F` closes its window as the close button does (through `onCloseRequest`), and `taskkill /F` ends it without cleanup.

## Plugins

A plugin is an npm package that adds JavaScript commands, optionally over a native library of its own (Rust, C, Zig… anything with a C ABI), like Flutter plugins or React Native Turbo Modules. The app installs it and passes it to `createApp`:

```tsx
import hello from "tarve-plugin-hello";

const app = createApp(View, { plugins: [hello] });
await hello.client(app).add(2, 3);    // typed: Promise<number>
await app.invoke("hello.add", 2, 3);  // the same command by id
```

**Writing one.** `definePlugin` takes the package name, its semver `version` and `setup(ctx)`, which runs once per app before the window opens. The functions `setup` returns become commands (`<namespace>.<name>`); `ctx.registerCommand` adds more.

```ts
import { definePlugin } from "@tarve/core";

export default definePlugin({
  name: "tarve-plugin-hello",
  version: "0.1.0",
  namespace: "hello",
  tarvePluginApi: 1,
  root: import.meta.dirname,
  setup(ctx) {
    const lib = ctx.loadLibrary({ hello_add: { args: ["i32", "i32"], returns: "i32" } });
    ctx.onReady(() => { /* window is up */ });
    ctx.onClosed(() => { /* release resources; loaded libraries close after this */ });
    ctx.onOpenUrl(url => { /* the app's protocols, as app.onOpenUrl */ });
    return { add: (a: number, b: number) => lib.symbols.hello_add(a, b) };
  },
});
```

`ctx.request(command, { expect })` sends a protocol request to the Tarve runtime and checks the answer type (what `app`'s own dialogs and permissions use). `ctx.loadLibrary(symbols)` or `ctx.loadLibrary({ "win32-x64": "…", "linux-x64": "…" }, symbols)` opens the library with the runtime's FFI: `bun:ffi` on Bun, `node:ffi` on Node.js 26.10+, `tjs:ffi` on txiki.js and on Android's QuickJS-ng (whose APK packs the `android-arm64`/`android-x64` library as `lib/<abi>/lib<name>.so`; up to 8 integer/pointer and 8 floating-point arguments, no variadic functions, 64-bit results and tagged heap pointers above 2^53 as `BigInt`); elsewhere it throws `PluginFfiUnsupportedError`. Symbol types are `i8`…`u64`, `f32`, `f64`, `bool`, `ptr`, `buffer` (arguments) and `void`; the returned `symbols` are typed from the declaration.

A symbol declared `async: true` runs each call on a native worker thread and returns a Promise, so a slow call (a network handshake, a disk scan) never freezes the UI: `const lib = ctx.loadLibrary({ ssh_connect: { args: ["buffer", "u32"], returns: "i32", async: true } }); const code = await lib.symbols.ssh_connect(host, 22);`. Each open library has one worker: its async calls (symbols and `lib.pointerFunction`s) run in order, one at a time (synchronous symbols still run on the JavaScript thread, possibly at the same time, so the library must allow that). Every `openPluginLibrary`/`ctx.loadLibrary` call gets a worker of its own, even for a library already open: open it once more for calls that must not wait behind a slow one. Buffer arguments are kept alive until the call ends (do not change or transfer them meanwhile); a view of a detached ArrayBuffer is refused with a TypeError, here and by `pointerFunction`; i64/u64/ptr results come back as `BigInt` on every runtime. The call goes through Tarve's own library (the `pointerFunction` path: up to 4 buffer arguments, 16 arguments on Windows x64, register arguments only on x86-64/arm64 elsewhere), which takes one more reference to the library by the same path (the copy the runtime's FFI loaded) and releases it on `close()`; the result wakes the JavaScript thread through the threadsafe-callback queue. A call that fails on its worker rejects. Verified on Bun, Node.js 26.10+ and txiki.js, and on Android's QuickJS runtime on a Galaxy S23 (arm64, Android 17) and an x86_64 emulator (API 35) with `bun run smoke:android-features` (`scripts/smoke-android-features.tsx`: order, a 500 ms call while timers and the UI keep running, 64-bit results, rejections, `close()`, threadsafe callbacks from system threads). `--runtime bun` on Android cannot use it, since its native library lives in another process: opening a library with an async symbol throws an error saying so. `close()` waits for calls in flight before unloading the library; calls after it reject.

`pointerFunction(address, { args, returns })` (from `@tarve/core`) binds a C function you only have the address of, such as a COM method from a vtable or a function `GetProcAddress` found by ordinal, with the same types. It works the same on Bun, Node.js, txiki.js and Android's QuickJS: every runtime calls through Tarve's native library (`tarve_ffi_call`), which picks a prototype compiled in for the platform's calling convention, so nothing is generated at run time. Returns of `i64`, `u64` and `ptr` are `BigInt`; up to 4 `buffer` arguments; Windows x64 takes up to 16 arguments, arm64 and x86-64 elsewhere up to 8 (arm64) or 6 (x86-64) integer/pointer and 8 floating-point arguments. Other signatures, variadic functions and structs by value are refused (`PluginFfiUnsupportedError` when bound).

`pointerFunction` calls on the JavaScript thread and refuses `async: true` with a TypeError. To call by address off it, bind through a library: `lib.pointerFunction(address, signature)`, on what `openPluginLibrary` or `ctx.loadLibrary` returns, takes the same signatures; with `async: true` each call runs on that library's worker, in order with its async symbols, and returns a Promise (without it, it is `pointerFunction`). COM wants one thread for `CoInitializeEx`, the objects it creates and their methods: declare those `async` on one library and bind the vtable methods to it, as below. A library closed refuses new bindings, and its async calls reject.

```ts
import { openPluginLibrary, pointerFunction } from "@tarve/core";

// IUnknown::Release, slot 2 of a COM object's vtable.
const vtable = readPointer(object); // your own memory read
const release = pointerFunction(readPointer(vtable + 2n * 8n), { args: ["ptr"], returns: "u32" });
release(object);

// The same off the JavaScript thread: COM initialized, the object created and called on ole32's worker.
const ole32 = openPluginLibrary("ole32.dll", {
  CoInitializeEx: { args: ["ptr", "u32"], returns: "i32", async: true },
  CoCreateInstance: { args: ["buffer", "ptr", "u32", "buffer", "buffer"], returns: "i32", async: true },
});
await ole32.symbols.CoInitializeEx(null, 0); // COINIT_MULTITHREADED
const created = new BigUint64Array(1);
await ole32.symbols.CoCreateInstance(clsid, null, 1, iid, created); // CLSCTX_INPROC_SERVER
const releaseOnWorker = ole32.pointerFunction(readPointer(readPointer(created[0]!) + 2n * 8n), { args: ["ptr"], returns: "u32", async: true });
await releaseOnWorker(created[0]!);
```

**package.json.** The `tarve` field makes a package discoverable (`discoverPlugins`, `loadPlugins`) and tells `tarve build` which library to embed per target:

```json
"tarve": {
  "tarvePluginApi": 1,
  "plugin": "./dist/plugin.js",
  "native": {
    "win32-x64": "./native/hello.dll",
    "linux-x64": "./native/libhello.so",
    "darwin-arm64": "./native/libhello.dylib",
    "android-arm64": "./native/android/libhello.so"
  }
}
```

`tarve build` and `tarve package` (`--runtime bun`, `node` and `txiki` alike) embed the target's library of every plugin among the app's `dependencies` and extract it once on first use, like Tarve's own runtime; macOS bundles get it in `Contents/Frameworks`. Android builds of TSX apps (`tarve build` and `tarve dev`, on QuickJS-ng and `--runtime bun` alike) pack each plugin's `android-arm64`/`android-x64` library into the APK or AAB as `lib/<abi>/<file>`, so it must be named `lib<name>.so` and not reuse a name of Tarve's own libraries; Go apps load no plugins. A declared library missing for the build target fails the build.

A plugin that needs Android permissions or manifest entries declares them in the same field; Android builds merge them into the app's manifest (each once, beside the app's own `tarve.android.permissions`): `permissions` as the app's, `manifest` elements inside `<manifest>` and `application` elements inside `<application>`, each one XML element:

```json
"tarve": {
  "plugin": "./dist/plugin.js",
  "android": {
    "permissions": ["CAMERA"],
    "manifest": ["<uses-feature android:name=\"android.hardware.camera\" android:required=\"false\"/>"],
    "application": ["<meta-data android:name=\"com.example.scanner.KEY\" android:value=\"…\"/>"]
  }
}
```

A plugin that uses a device Windows guards with a privacy switch declares its MSIX device capability in `tarve.windows.deviceCapabilities` (`["microphone"]`, `["webcam"]`…); `tarve package --format msix` adds a `<DeviceCapability>` for each, once, to the app's manifest, so the packaged app gets its own switch under Settings > Privacy & security.

`${applicationId}` in an entry or a permission becomes the app's package name (a provider's `android:authorities`). A plugin with Java code lists its source directories in `java`; they compile with the runtime's classes into the APK's dex. Java libraries it builds on go in `libraries`, each a Maven artifact pinned by its sha256 (`{ "maven": "com.android.billingclient:billing:8.3.0@aar", "sha256": "…" }`, a `.jar` without `@aar`) or a file inside the plugin (`{ "path": "./libs/vendor.aar" }`): the build downloads each artifact once into the Tarve cache, from Google's Maven repository or Maven Central (or the comma-separated mirrors in `TARVE_MAVEN_REPOSITORIES`), refuses one whose digest differs, compiles the plugin's Java against them, packs their classes, an AAR's resources (with the R classes its code reads), assets and native libraries for the APK's ABIs, and merges their manifests into the app's. The list is the whole closure, dependencies are not resolved; when two plugins list one module, the higher version is packed. On Android a plugin's native library reaches Java through the runtime: `dlsym` of `tarve_plugin_android_java` in `libtarve_native.so` gives the JavaVM and the activity, whose class loader finds the plugin's classes (register their native methods with `RegisterNatives`), so nothing of the plugin needs to run as the app starts. [plugins/purchases](plugins/purchases) does all of this; [`plugins/push`](plugins/push/package.json) uses it for Firebase Cloud Messaging.

A plugin with Java of its own (a `JobService`, a receiver) names its source directories in `tarve.android.java` (a list of paths against the package): Android builds compile them with Tarve's runtime Java into the APK's `classes.dex`, so they can use `dev.tarve.*`, and the plugin declares its components through `application`. Its JavaScript reaches them through `tarve_android_java_call(class, method, argument, len)` of `libtarve_native.so` (open it with `openPluginLibrary`): it calls `public static String method(Context, String)` with the activity, or the Application in a headless run, and answers a byte handle (`tarve_bytes_take`), or 0 with `tarve_last_error` set to the exception. `dev.tarve.TarveHeadless.run(context, args)` runs the app's JavaScript (QuickJS-ng) with no window, `args` after the bundle in `process.argv`, and answers its exit code; it runs in a process that hosts no Tarve activity (the component's `android:process`), once per process. [`@tarve/plugin-background-tasks`](plugins/background-tasks) uses all three.

**Versioning.** `tarvePluginApi` is the major version of this plugin API (`PLUGIN_API_VERSION`, currently `1`). Additions keep the number; a breaking change to `definePlugin`, the context or the manifest raises it, and Tarve refuses plugins asking for a newer one. The plugin's own `version` is its semver; declare `@tarve/core` as a peer dependency. The native library's C ABI is the plugin's own contract (export a version function, as the sample does). See [examples/plugin-hello](examples/plugin-hello) for a Rust cdylib plugin with tests and a demo app, and [plugins/terminal](plugins/terminal) (`@tarve/plugin-terminal`) for an official one: `plugins/<name>/` holds its package.json (with the `tarve` manifest), `src/`, the `native/` crate (a standalone cdylib with its own empty `[workspace]`), tests, an example and a README.

## Automation and visual regression

`TestRenderer` exposes the supported automation surface over the same native renderer used by applications. It provides ID/text/role locators, pointer and keyboard actions, `waitFor`, `waitForIdle`, capture, and an optional hidden-window mode for CI runs that still require a real renderer surface.

```tsx
const test = await createTestRenderer(App, {
  renderer: "cpu",
  headless: true,
});

await test.getByRole("button", { name: "Save" }).click();
await test.getById("project-name").fill("Tarve demo");
await test.waitFor((snapshot) =>
  snapshot.nodes.some((node) => node.text === "Saved") || false
);

// After an interaction or app update starts a transition:
await test.advanceMotion(50);
const midpoint = await test.inspect();

await test.capture("dist/saved.png");
test.close();
```

`advanceMotion(milliseconds)` first flushes any queued declarative update, then advances the native motion clock without sleeping. Once used, that app instance stays on deterministic motion time, which makes intermediate geometry and captures reproducible. `waitForIdle()` also waits for `activeMotions === 0`.

Use `launchTestProcess` to isolate CPU/GPU test runs in child processes. `readPngRgba`, `comparePngCaptures`, and `assertPngMatches` are reusable pixel-regression helpers; Tarve's own visual smoke tests use the same public PNG decoder.

### From the command line: `tarve snapshot`

`tarve snapshot` runs an app without changing its code, optionally plays a short script once the first frame is drawn, saves the last frame as a PNG and closes:

```powershell
bunx tarve snapshot app.tsx                                   # app.png in the current directory
bunx tarve snapshot app.tsx --outfile shots/saved.png `
  --script "click:Settings;type:Ada;key:Enter;wait:200;capture:shots/mid.png" `
  --tree shots/tree.json                                      # also the node tree as JSON
```

Script steps are separated by `;` and each waits until the frame settles: `click:<text>` and `hover:<text>` target the node whose text or control label matches (exact first, then substring; the smallest box wins), `move:<x>,<y>` moves the pointer to a window point in logical pixels, `down` and `up` press and release the button (a drag is `move`, `down`, `move`, `up`), `wheel:<px>` scrolls under the pointer (positive is down), `type:<text>` types into the focused field, `key:<name>` presses a key (`Enter`, `Tab`, `Esc`, `Space`, arrows, `PageUp`, …), `wait:<ms>` sleeps and `capture:<path>` saves a PNG mid-script. `--keep` leaves the window open afterwards. A failing step prints its error and exits with code 1.

Built executables accept the same automation as flags or environment variables: `--tarve-script=…` / `TARVE_SCRIPT`, `--tarve-snapshot=shot.png` / `TARVE_SNAPSHOT`, `--tarve-inspect=tree.json` / `TARVE_INSPECT`, and `--tarve-keep` / `TARVE_KEEP=1`:

```powershell
dist/App.exe --tarve-script="click:Tasks;type:Hi;key:Enter" --tarve-snapshot=shot.png
```

### Coding agents: `tarve skill`

`tarve skill` prints an agent skill (`SKILL.md`) with Tarve's authoring API, CLI and the snapshot verification loop, so a coding agent (Claude Code, Codex, Cursor, …) can learn it in one command. Save it as a project skill with:

```powershell
bunx tarve skill --outfile .claude/skills/tarve/SKILL.md
```

A prompt to paste into an agent:

```text
Build a native desktop app with Tarve (@tarve/core).
1. Run `bunx tarve skill` and follow it.
2. Scaffold with `bun create tarve my-app --template basic --yes` (or reuse this project) and implement the app in TSX.
3. Run `bunx tarve snapshot app.tsx --outfile check.png` (add --script to reach other screens), look at the PNGs,
   fix clipped or overlapping text and empty states, then delete the temporary PNGs.
4. Tell me how to run it with `bunx tarve dev app.tsx`.

App brief: <what it does, main screens, style>
```

### Without a window: `@tarve/headless`

[`@tarve/headless`](packages/headless) runs the same tree, layout, text, input and CPU painter compiled to WebAssembly, so tests need no window, GPU or native library and run on any CI machine. Text uses bundled fonts and time only moves with `advanceMotion`, so captures are byte-identical across platforms.

```tsx
import { createHeadlessTestRenderer, matchImageSnapshot, renderToRgba } from "@tarve/headless";

const test = await createHeadlessTestRenderer(App); // the TestRenderer API above
await matchImageSnapshot(await renderToRgba(App, { scale: 2 }), "__snapshots__/app.png");
```

## Custom title bar

Render `TitleBar` inside `Window` to opt into Tarve-managed window chrome:

```tsx
<Window title="My app" width={1000} height={700}>
  <TitleBar title="My app" />
  <View flex={1}>
    {/* application */}
  </View>
</Window>
```

Tarve keeps native dragging, resize hit testing, and minimize/maximize/close behavior on supported platforms. Windows additionally applies Windows 11 corner and maximized/fullscreen border handling, and answers the system's hit test over the TitleBar's maximize button as its own maximize button, so hovering it shows Windows 11's snap layouts.

## Icons

Tarve includes native `Icon` and SVG primitives. The optional `@tarve/react-icons` package adapts static SVG icon components from libraries such as Lucide, Phosphor, Heroicons, and Tabler without adding React as a core Tarve dependency.

```ts
import {
  lucideReactAdapter,
  phosphorReactAdapter,
  reactSvgAdapter
} from "@tarve/react-icons";

const app = createApp(App, {
  componentAdapters: [
    reactSvgAdapter,
    lucideReactAdapter,
    phosphorReactAdapter
  ]
});
```

## Error handling

`createApp` accepts a structured application-level error handler:

```tsx
const app = createApp(App, {
  onError(event) {
    console.error(
      event.source,
      event.event,
      event.targetId,
      event.error
    );
  }
});
```

Recoverable callback, listener, hotkey, bridge, request, dialog, and update failures are reported through `onError`. A failed native update keeps the last confirmed tree.

`app.reportError(error, { source?, event? })` reports an error the app, or a package it uses, caught but cannot handle, as the app's own errors are: `onError` hears it with `source` `"app"` (the default) or `"listener"` (a callback the app called threw; in dev mode it puts up the error overlay as a listener's error does), or without `onError` it is logged. Any other `source` throws a `TypeError` and reports nothing. Go: `App.ReportError(err, tarve.ReportErrorOptions{Source, Event})`, heard by `OnError` as `source:event`; any other `Source` than `""` (`"app"`), `"app"` or `"listener"` returns an error and reports nothing.

## Development tools

Run an app in development mode with hot reload:

```powershell
$env:TARVE_DEV = "1"; bun --hot app.tsx
```

```bash
TARVE_DEV=1 bun --hot app.tsx
```

With `dev: true` (or `TARVE_DEV=1`):

- **Same-window remount:** when `bun --hot` re-evaluates the entry, `render()` remounts the new view into the already open window instead of opening a new one. `app.remount(view)` does the same explicitly and resets component state.
- **Runtime error overlay:** render, event-handler, listener, and hotkey errors replace the view with an in-window overlay (source, message, scrollable stack). *Dismiss* renders the app again; saving a fix remounts it. Errors during the first render still reject `ready`.

Independently of dev mode, the native frame-time overlay draws the CPU cost of the last 120 presented frames against a 16.7 ms budget line:

```tsx
const app = createApp(App, { frameOverlay: true }); // or TARVE_FRAME_OVERLAY=1
app.setFrameOverlay(false);
```

Neither tool schedules frames on its own, so an idle window still presents zero frames. The graph refreshes on the next repaint.

### Inspector

```bash
bunx tarve dev app.tsx --inspect   # or npx tarve dev / tarve run --inspect
```

`createApp(App, { dev: { inspector: true } })` or `TARVE_INSPECTOR=1` do the same. A second window shows the live tree of components and native nodes (×N = renders), the selected node's props, resolved style and computed layout box, and an event log. **Pick node** highlights the node under the pointer in the app window; **Expand all** / **Collapse** fold the tree. (`TARVE_INSPECT=<file>` is the unrelated automation switch that writes the tree to a file and exits.)

The **Style** panel lists the selected host node's authored style (the `style` prop of the component that rendered it) and its resolved style; editing a value (JSON, `{ top: 4 }` or plain text; empty removes it) applies it to the running app at once, resolved as the same value in the source would be (viewport units for the window's size, again on a resize; theme tokens, CSS colours, shadows, transforms), marks the property `*` and the node `edited`, and **Revert** / **Revert all** undo it. An edit replaces everything the property paints (`background` also the layers a background list put in `backgroundLayers`). A value native cannot read or would ignore for that property (an unknown theme token, a state style that sets what native does not apply in it) is refused with the reason, in the inspector's own words on every runtime. Edits live only in the running app: **Copy as code** puts the node's `style={…}` with the edits on the clipboard, written so it compiles to what the app shows (whatever else writes an edited property, its values in variants such as `last` or `dark`, and logical keys that would land on it, are left out), and nothing writes to source. Above the inspected node the app window draws the box model (margin, border, padding, content with sizes), flex lines and the space between items, and grid tracks, gaps, line numbers and item areas, each toggled in the panel; the overlays are drawn on top, move nothing and are hidden from assistive technology.


## Examples

The [`examples/`](https://github.com/omarcosr/tarve/tree/main/examples) directory in the repository is an independent Bun consumer project using only public Tarve APIs. From a clone:

```powershell
bun run setup:examples
cd examples
bun run check
bun run basic
bun run counter
bun run components
bun run forms
bun run intrinsics
bun run large-list
bun run rich-content
bun run diff
bun run motion
bun run studio
bun run performance
bun run tailwind
bun run fox          # glTF model viewer: animation clips, orbit camera
bun run instancing   # thousands of GPU-instanced cubes with native frame phases
bun run scene-ui     # a 3D product configurator inside ordinary UI
bun run canvas-live  # a live Canvas 2D dashboard drawn every frame
bun run editor-minimal # an editor drawn on the text client and text layout APIs
```

From the repository root, `bun run dev --entry examples/<name>/<name>.tsx` runs an example with hot reload and the development tools enabled.

`setup:examples` builds host-local package staging itself; it does not require the universal publishable tarball.

All example UI copy and example documentation is written in English.

## Platform notes

Linux file dialogs use the XDG desktop portal through `rfd`. Opening external links uses `xdg-open` when available and falls back to `gio open`.

On WSLg, Tarve prefers winit's X11 backend when `DISPLAY` is available; native Linux keeps winit's normal Wayland/X11 auto-selection. This avoids WSLg-specific Wayland `Broken pipe` event-loop failures without changing backend selection on ordinary Linux desktops.

## Contributing

Building Tarve from source, the test and smoke-test gates, and the release process are documented in [CONTRIBUTING.md](https://github.com/omarcosr/tarve/blob/main/CONTRIBUTING.md). Project notes: [production readiness](https://github.com/omarcosr/tarve/blob/main/PRODUCTION.md), [performance measurements](https://github.com/omarcosr/tarve/blob/main/PERFORMANCE.md), [release process](https://github.com/omarcosr/tarve/blob/main/RELEASE.md).

Related repositories: [tarve-website](https://github.com/omarcosr/tarve-website) (the tarve.dev documentation site; clone it inside a core checkout as `website/`) and [tarve-media](https://github.com/omarcosr/tarve-media) (launch film). Layout: [docs/repo-layout.md](https://github.com/omarcosr/tarve/blob/main/docs/repo-layout.md).

## Current scope

Tarve is pre-1.0 and currently targets **Windows x64 and Linux x64**, with Android (arm64, x86_64) APKs and App Bundles from `tarve build --target android`. An app starts with one native window per process; `app.openWindow(view, options)` opens more on the same event loop, each with a handle of its own (`update`, `close`, `closed`, `onEvent`…). Those windows take a subset of the app options (`OpenWindowOptions`: `renderer`, `lowPower`, `maxFps`, `rememberWindow`, `closeBehavior`…); the tray, notifications and system media controls stay with the first window, and closing the first window closes every other one.

## License

Tarve is licensed under the [Apache License 2.0](https://github.com/omarcosr/tarve/blob/main/LICENSE).
