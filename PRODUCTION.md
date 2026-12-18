# Production readiness

Objective: ship Tarve as a publishable native GUI toolkit for Bun/TypeScript with a Rust Taffy + Parley + Vello backend. The supported production targets are **Windows x64** and **Linux x64**, under Bun 1.4+ or Node.js 26.10+.

## Current verified baseline

- TypeScript package checking: `bun run check` passes.
- Rust lint gate: `cargo clippy --manifest-path native/Cargo.toml --all-targets -- -D warnings` passes.
- Core/UI suite: **336 Bun tests** pass (`bun test packages/core`).
- Native suite: **298 Rust `#[test]` functions** (some Windows-only), including deterministic AccessKit tree/action/TextPattern/scroll-alignment, horizontal/bidirectional scroll, bounded grid-track coverage and independent ABI/protocol mismatch handling.
- The protocol is currently **v71** on the TypeScript, Rust and Go sides (`PROTOCOL_VERSION` in `packages/protocol/src/index.ts`, `VERSION` in `native/src/protocol.rs`, `ProtocolVersion` in `go/tarve/app.go`); the native C ABI is independently versioned at **v14** (`ABI_VERSION` in `native/src/bridge.rs`) and checked before startup.
- The npm package `@tarve/core` includes JS, JSX runtime, declarations, the CLI and both the Windows x64 and Linux x64 native runtimes.
- External-consumer and standalone-EXE smoke tests are part of `bun run verify`.
- Real GPU visual regression is a mandatory release gate: `bun run verify` runs `test:visual` after package/EXE smoke validation, and `bun run release:check` is the CI/release entry point for the same gate.
- Latest full validation on this tree: `bun run verify` **PASS**, including release-policy checks, synchronized product-version policy, independent ABI/protocol tests, the integrated `test:visual` gate against the freshly packed/installed artifact, Windows x64 `smoke:accessibility`, package/standalone-EXE smoke and stale-package-output coverage.
- Tarve does not Authenticode-sign its runtimes; applications built with `tarve build` are signed by their authors, for example through `tarve release --sign`. The npm tarball carries npm provenance and SHA-256 release metadata.

## Production foundations already implemented

- [x] Retained Taffy layout tree, property patches, stable IDs and separated layout/text/paint invalidation.
- [x] Parley text shaping, Unicode editing, pointer selection, clipboard operations and grapheme-aware deletion.
- [x] `Input` types (`text`, `password`, `email`, `number`, `search`, `tel`, `url`), including native password masking and numeric-edit filtering.
- [x] Native vertical scrolling with clipping, draggable scrollbar, configurable `Scroll.speed` and focus-to-visible behavior.
- [x] Composite `Button` children and native horizontal/bidirectional `ScrollArea`: text-only buttons retain the compact native path, while icon/text/layout composition remains one focusable/clickable semantic button; scroll areas support vertical/horizontal/both axes, 2D wheel/trackpad offsets, axis scrollbars, focus/UIA scroll-into-view and a backward-compatible scalar `onScroll` plus `onScrollPosition`.
- [x] Fixed-height `VirtualList` with bounded native layout-node count.
- [x] Modal portals, focus trap, outside dismissal, Escape handling and focus restoration.
- [x] Popup triggers preserve existing interactive `Button`/`Pressable`/native controls rather than nesting a competing interactive wrapper.
- [x] `DropdownMenu`, `ContextMenu`, `Combobox`, `Command` and `CommandPalette` use native roving keyboard focus; disabled entries are skipped and Enter/Space activates focused pressable items.
- [x] `Window.onCloseRequest` can cancel an OS/custom-titlebar close request with `event.preventDefault()`; `app.close()` remains unconditional.
- [x] App lifecycle on Windows and Linux: `app.quit()` and Ctrl+C/SIGTERM go through `onQuitRequest`, which can keep the app (a second signal still exits at once); `keepRunning` leaves the app running with no window open (hidden on Windows and X11, destroyed on Wayland, reopened by `show()`/`activate()`) with `onLastWindowClosed`; `onSessionEnd` holds WM_ENDSESSION (Windows, at most 4 s, native requests answered meanwhile) or a logind delay inhibitor (Linux shutdown and reboot) until the app saved; `relaunch()` starts the program again with the same arguments, from the directory it started in, after cleanup, and the old process exits (under `tarve run`/`tarve dev` the CLI starts it again); a stop signal or an app error during the relaunch starts nothing. The same in the Go host (`Quit`, `OnQuitRequest`, `KeepRunning`, `OnLastWindowClosed`, `OnSessionEnd`, `Relaunch`; `Run` returns once the new process started). macOS and Android report `keepRunning`, `onSessionEnd` and `relaunch` as unsupported. A Linux logout is not a session-end event: only with logind's `KillUserProcesses=yes` does it send SIGTERM (a kept app holds it until systemd's stop timeout); otherwise the app loses its display. `smoke:lifecycle` covers the window-dependent parts.
- [x] App keyboard shortcuts through `app.registerHotkey("Ctrl+S", handler)` (while a Tarve window has focus) with canonical modifier/key normalization.
- [x] System-wide hotkeys through `app.registerGlobalHotkey` / `unregisterGlobalHotkey` / `unregisterAllGlobalHotkeys` (Go: `RegisterGlobalHotkey`…): `RegisterHotKey` on Windows, `XGrabKey` in every lock-modifier state on every screen on X11, following keyboard mapping changes, the XDG desktop portal's GlobalShortcuts on Wayland, whose waits are bounded but for the user's dialog, which no unregister waits for; a conflict with another app is reported, never ignored; macOS and Android answer `supported: false`. Covered by `smoke:global-hotkeys` (SendInput into another process's foreground window), `scripts/test-linux-hotkeys.sh` (Xvfb with two screens, XTEST, xkbcomp layouts) and `scripts/test-linux-portal.sh` (fake portals on a private bus).
- [x] Native Windows file dialogs through `openFileDialog`, `openFilesDialog`, `openFolderDialog` and `saveFileDialog`, including title/directory/file-name/filter options and cancellation results.
- [x] `TreeView` with controlled expansion/selection, vertical roving focus and keyboard expand/collapse.
- [x] `DataGrid` distinct from `DataTable`, with fixed-row virtualization, local/manual filtering, local/manual sorting, controlled single/multiple selection and keyboard row navigation/activation.
- [x] Application-level JavaScript exception containment with structured `onError`, deterministic startup rejection, isolated handlers/listeners/hotkeys, transactional native updates and rollback to the last confirmed tree after recoverable failures.
- [x] GPU/surface/device recovery: `Outdated`, `Timeout`, `Occluded` and `Lost` presentation states recover without terminating the app; wgpu device-loss/uncaptured-error callbacks feed a bounded graphics state machine that can rebuild Device/Queue/Vello/surface state, fail over Vulkan/DX12 on Windows, preserve CPU tree/scene/focus/scroll/image state and keep frame counters monotonic across graphics generations.
- [x] Complete native IME composition for `Input` and `TextArea`: visual preedit/selection, selection replacement and commit/cancel lifecycle, UTF-8 byte cursor handling, candidate positioning from the same Parley-shaped caret used for rendering (including wrapping, scrolling and text alignment), controlled-value reconciliation with stale-event rejection, password masking and final number-input validation.
- [x] Native Windows accessibility bridge through AccessKit/UI Automation: stable semantic IDs, names/roles/states/actions, focus notifications, range values, live regions, modal scopes, UIA TextRange-aligned scroll-into-view and `Field` label/description/error/required/invalid associations. Editable `Input`/`TextArea` nodes expose Value/Text patterns with grapheme-aware multiline/bidirectional text geometry and selection, password values remain masked, selectable controls expose UIA-supported selection/toggle semantics and modal fallback focus uses the same caret/scroll initialization path as normal focus. AccessKit tree projection is lazy: normal input/scroll/update paths do no accessibility layout/tree work until a Windows UIA client activates the provider, and active accessibility sync performs layout/geometry only rather than eagerly rebuilding the Vello scene. The real Windows UIA provider is exercised automatically by `smoke:accessibility`.
- [x] npm tarball consumer tests validate the installed declarations rather than only workspace types.
- [x] Standalone Windows executable build embeds the Bun app/runtime and native DLL and runs with no development repository on PATH.
- [x] Idle event loop performs no continuous frame polling.

## Release and operational hardening

- [x] Windows x64 CI in `.github/workflows/ci.yml` installs locked Bun/Rust dependencies and runs the full `release:check` gate, with visual captures uploaded as artifacts. The workflow is configured for pushes, pull requests and manual dispatch; remote execution still occurs when GitHub runs that workflow.
- [x] `test:visual` is a mandatory release gate inside `bun run verify` / `bun run release:check`, after package and standalone-EXE smoke validation.
- [x] Packaging removes stale `dist/npm`, `dist/types`, `native/win32-x64` and prior `dist/*.tgz` outputs before rebuilding; a focused Bun regression test verifies stale generated files cannot survive while unrelated visual artifacts are preserved.
- [x] Product SemVer is synchronized across root/core/protocol/`bun.lock`/Cargo/Cargo.lock by `version:set`, enforced by `version:check` / `release:policy`, while protocol schema versioning remains independent.
- [x] The native C ABI is versioned independently from the JSON protocol (current numbers in the baseline above), with TS/Rust agreement checks and independent mismatch regressions.
- [ ] Bound/coalesce the native event `VecDeque` for high-rate events such as hover/scroll/frame notifications.
- [x] Persistent crash logs: a `tarve build` executable writes the error that ends `render()` to `<config>/logs/crash-<time>.log` and names it in a native error dialog (`packages/core/src/fatal.ts`).
- [ ] Add structured diagnostics: selected GPU/backend/adapter, startup failures, renderer/device failures and optional persistent startup logs.
- [ ] Test sustained interaction and startup/presentation latency on multiple Windows releases and multiple NVIDIA/AMD/Intel GPUs.
- [x] Tagged releases verify that the final npm tarball contains exactly the staged Windows and Linux runtimes, emit SHA-256 release metadata and publish (with npm provenance) only after the full release gate passes.
- [x] License policy is explicit and release-gated: Tarve uses **Apache License 2.0** (`Apache-2.0`) across the root package, private workspace packages and native crate, with the canonical `LICENSE` text included in distribution artifacts; the native crate remains non-publishable independently.

## Known scope limits / important follow-up components

- Multi-window is limited: `app.openWindow` opens further windows on the first window's event loop with a subset of the app options (`OpenWindowOptions`); the tray, notifications and system media controls stay with the first window, and closing it closes every other one. Child, modal and popup windows are owned by the first window only (a window opened with `openWindow` cannot open another), and the Go host has none of them (it opens one window).
- OS window features by platform: `contentProtection` works on Windows only (neither X11 nor Wayland lets a client exclude itself from captures; Linux reports an `error`). `allWorkspaces` on Windows relies on tool windows appearing on every virtual desktop (no documented pin API), which also drops the taskbar button. On Wayland, `aspectRatio`, `allWorkspaces`, `setIcon`, child/modal owners, popup placement and the `minimize`/`restore`/`move` window changes are unavailable and report an `error`. macOS (not shipped) reports "unsupported" for `aspectRatio`, `contentProtection`, `allWorkspaces`, `setIcon`, `onWindowChange` and owned windows. Android (one full-screen window) reports "unsupported" for `maxWidth`/`maxHeight`, `clickThrough`, `aspectRatio`, `contentProtection`, `allWorkspaces`, `setIcon` and `onWindowChange`. Linux popups stay inside `_NET_WORKAREA` on X11 (one rectangle for all monitors, cut to the popup's monitor); a tray popup opens where the tray host last said the icon was clicked, so one opened later without a click (from a shortcut, say) appears at that last click point, which goes stale if the panel moves before the next click. Wayland cannot place popups: they open where the compositor puts them.
- `Calendar`/`DatePicker`, `Menubar` and `HoverCard` still need deeper desktop keyboard/focus semantics.
- `DataTable` remains the lightweight static table API; use the new `DataGrid` when sorting/filtering/selection/virtualization are required.
- `Toast`/`Toaster` are render-driven and do not yet provide an owned timed queue/live-region implementation.
- Number spin buttons, MultiSelect/TagInput, DateRangePicker/TimePicker, ColorPicker, dropzone, Toolbar/SplitButton and StatusBar remain optional toolkit expansion work rather than runtime blockers.

## Release completion criteria

For a release, the shipped npm tarball must pass `bun run release:check` (the same full gate as `bun run verify`), which includes the mandatory real-GPU `test:visual` regression and release-policy/version checks.

Official third-party release artifacts must be produced by the tag workflow in `.github/workflows/release.yml`, with a tag exactly matching `v<product-semver>`. The detailed license/version/release procedure is documented in `RELEASE.md`.

For a broad public **production-ready / 1.0** claim, complete the applicable distribution/diagnostics hardening above, and document/test the intentionally supported platform/lifecycle limits.
