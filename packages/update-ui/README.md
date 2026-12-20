# @tarve/update-ui

A Sparkle-style update experience for [Tarve](https://github.com/omarcosr/tarve) apps, built on `@tarve/core`'s update API (`checkForUpdate`, `downloadUpdate`, `installUpdate` with rollback, `confirmUpdate`): a "Check for Updates…" action, scheduled background checks the user can turn off, a window with the new version, its download size and release notes, download progress with Cancel, "ready to install — relaunch now or on quit", error and offline pages, and, on the next launch, "updated to X" or "rolled back to Y".

```ts
import { AppMenuBar, Window, createApp } from "@tarve/core";
import { createUpdater, UpdateSettings } from "@tarve/update-ui";

const updater = createUpdater({
  url: "https://example.com/app/latest.json",   // tarve release's signed manifest
  publicKey: "…",                                // tarve keygen
});

const app = createApp(() => (
  <Window title="App">
    <AppMenuBar items={[{ label: "&Help", items: [updater.menuItem()] }]} />
    {/* in your preferences: */}
    <UpdateSettings updater={updater} />
  </Window>
));
updater.attach(app);
```

`tarve build --version 1.2.0` bakes the version the updater compares with (`currentVersion` overrides it). Publish releases with `tarve release` (see the root README, Auto-updates); `--notes` becomes the release notes, rendered as Markdown.

## What it does

- **Cost at startup: none.** `attach(app)` only waits for the app's first frame. `startupDelay` (3 s) after it, the updater reads its settings file and runs a check if one is due. Nothing is fetched, read or scheduled before.
- **Automatic checks** every `checkInterval` (24 h), from the last check (a cancelled one counts), so a restart does not check again early. The user's choice (`setAutomaticChecks`, `setCheckInterval`, or the `<UpdateSettings>` panel: a switch, Hourly / Daily / Weekly / Monthly, Check Now and the last check's time) is kept in `<appConfigDirectory()>/update-ui.json` (`settingsFile`), written durably; each change is made to the file as it is then, so two running copies of the app keep each other's changes, and an automatic check reads it again before it runs and before it offers a version, so automatic checks turned off, Skip This Version and Remind Me Later in one copy hold in the other. An automatic check that finds nothing, fails or cannot reach the server shows nothing; one that cannot reach the server tries again within the hour.
- **Check for Updates…** (`updater.checkForUpdates()`, or `updater.menuItem()` for `app.menuBar`, `<AppMenuBar>`, a tray or popup menu) opens the update window and shows the result: up to date, the new version, or what went wrong. During an automatic check it shows that check rather than starting another.
- **A new version**: its version and yours, the download size, and the release notes. *Install Update* downloads it (only the delta when the release has one for this build) with a progress bar and *Cancel*. *Skip This Version* stops automatic checks from offering it (Check for Updates still does); *Remind Me Later* (and closing the window) waits `remindLaterDelay` (24 h). Where this copy cannot replace itself (`canInstallUpdate()` is false: under `Program Files`, a package manager), it says so instead of offering to install.
- **Ready to install**: *Relaunch Now* quits the app (asking its `onQuitRequest` handlers), installs, and starts the new version; on Windows and Linux with `installUpdate`'s rollback, so a version that does not start, or does not confirm within 30 s, is put back. *Install on Quit* closes the window; the update installs when the app quits (a quit no handler kept, or its window closing), and the new version runs at the next start; an `app.relaunch()` of the app's own starts the new version.
- **Errors**: HTTP errors, a bad signature, a download that fails its checks; and **offline**, when the server cannot be reached at all. *Try Again* retries the check or the download. What fails outside the window reaches the app's `onError` through `app.reportError`: `source: "app"` with `event` `update-ui:confirmUpdate`, `update-ui:saveSettings`, `update-ui:installOnQuit` or `update-ui:openWindow`, and `source: "listener"` with `update-ui:subscribe` or `update-ui:onLaunchOutcome` for a listener that throws; while no app is attached it is logged.
- **The next launch**: the new version confirms its trial (`confirmUpdate()`) at its first frame, and after `startupDelay` the window says "Demo was updated to 1.0.1" with the release notes. A launch of the previous version after the update was rolled back says "1.0.1 could not start … rolled back to 1.0.0" (the core does not offer that build again); one after `installUpdate` threw says the install failed. `onLaunchOutcome` hears these too; `showLaunchOutcome: false` keeps the window closed.

## API

`createUpdater(options)`: `url`, `publicKey`, and optionally `currentVersion`, `appName` (default: the app's name), `automaticChecks` and `checkInterval` (defaults until the user chooses), `startupDelay`, `remindLaterDelay`, `rollback` (installUpdate's, for Relaunch Now; default on Windows and Linux), `confirmUpdate` (default true; false when the app confirms itself, e.g. after it reached its server), `showLaunchOutcome`, `onLaunchOutcome`, `settingsFile`, `window` (its title, size, theme, and `app.openWindow` options), `name`, `platform`, `allowInsecure`, `executable`, `download` (`path`, `delta`), `fetch` and `clock` (tests).

The updater: `attach(app)`, `checkForUpdates()`, `install()`, `cancel()`, `skipVersion()`, `remindLater()`, `relaunch()`, `installOnQuit()`, `retry()`, `dismiss()`, `showWindow()`, `setAutomaticChecks(on)`, `setCheckInterval(ms)`, `menuItem({ label?, accelerator? })`, `subscribe(listener)`, and `state` (one of `idle`, `checking`, `upToDate`, `available`, `downloading`, `ready`, `installing`, `error`, `updated`, `rolledBack`), `settings`, `launchOutcome`, `window`.

`<UpdateView updater>` is the window's content, to show the same pages elsewhere too (a preferences tab); `<UpdateSettings updater>` is the preferences panel. Their buttons have ids (`update-install`, `update-relaunch`, `update-settings-automatic`…) for tests.

## Runtimes

The same on Bun, Node.js and txiki.js: `bun test packages/update-ui` and `bun run smoke:update-ui-runtimes` (Node.js and txiki.js) run the same scenarios against a fake update server and a controlled clock; `bun run smoke:update-ui` builds two versions of an app and updates one into the other through the window.
