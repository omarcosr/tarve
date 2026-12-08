# Stable text layout

A label above a long list changes 240 times. When the only change is a plain `Text` that a single-line flex column stretches across a width nothing inside sets, and the new text still fits that width on one line at the same height, the text keeps its box and nothing is laid out (`Tree::stretched_text_line` in `native/src/tree/boundaries.rs`). The probe measures that against a build of `main`; the check compares node snapshots and PNG captures of both builds byte for byte, across a resize, a label that wraps and a short label again.

## Reproduce

From the repository root, on Windows. Both executables bundle the same app; only the native library differs.

```powershell
git worktree add --detach work/main main
$env:TARVE_NATIVE_PROFILE = 'release-dev'
Push-Location work/main
bun scripts/build.ts --release --outfile ../layout-perf/tarve_native-main.dll
Pop-Location
bun scripts/build.ts --release --outfile work/layout-perf/tarve_native-branch.dll

foreach ($build in 'main', 'branch') {
  $env:TARVE_PREBUILT_NATIVE = (Resolve-Path "work/layout-perf/tarve_native-$build.dll").Path
  bun scripts/build.ts --exe --entry bench/stable-text-layout/probe.tsx --runtime bun --outfile "work/layout-perf/probe-$build.exe"
  bun scripts/build.ts --exe --entry bench/stable-text-layout/check-geometry.tsx --runtime bun --outfile "work/layout-perf/check-$build.exe"
}
Remove-Item Env:TARVE_PREBUILT_NATIVE

$env:HISTORY = '0'; $env:MINIMIZED = '0'; $env:CELLS = 'updates:auto'; $env:ROWS = '2000'; $env:VARIANT = 'base'
bun run bench:compare work/layout-perf/probe-main.exe work/layout-perf/probe-branch.exe
bun bench/stable-text-layout/check.ts work/layout-perf/check-main.exe work/layout-perf/check-branch.exe
```

`VARIANT=base` updates through `app.update()`, `VARIANT=signal` through a `signal()` binding. `CELLS=stress:cpu` with `ROWS=10000` runs the large scene. Compare `layoutMs`, `frameMs` and `busyCpuPct`, and check that both builds deliver about the same `busyFrames`.
