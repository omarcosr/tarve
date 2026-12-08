# Scroll range benchmark

Paint, pointer hit testing and hover visit only the children of a long list that reach the window, found by binary search while their bounds lie in layout order (`children_in_y` in `native/src/tree.rs`). `probe.tsx` scrolls a regular `Scroll` of 10,000 rows. Compare a build of this tree with a build of the commit before scroll ranges became the default: both executables bundle the same probe and JavaScript, only the native library differs.

## Reproduce

From the repository root, with `$before` set to that earlier commit:

```powershell
$before = '<commit before scroll ranges>'
$env:TARVE_NATIVE_PROFILE = 'release-dev'
git worktree add --detach work/scroll-range/before-src $before
Push-Location work/scroll-range/before-src
bun install
bun scripts/build.ts --release --outfile ../native-before/tarve_native.dll
Pop-Location
bun scripts/build.ts --release --outfile work/scroll-range/native-range/tarve_native.dll
foreach ($variant in 'before', 'range') {
  $env:TARVE_PREBUILT_NATIVE = (Resolve-Path "work/scroll-range/native-$variant/tarve_native.dll").Path
  bun scripts/build.ts --exe --entry bench/scroll-range/probe.tsx --runtime bun --outfile "work/scroll-range/$variant.exe"
}
Remove-Item Env:TARVE_PREBUILT_NATIVE

$env:HISTORY = '0'
$env:MINIMIZED = '0'
$env:CELLS = 'scroll:auto'
$env:ROWS = '10000'
$env:JSON = 'work/scroll-range/compare.json'
bun run bench:compare work/scroll-range/before.exe work/scroll-range/range.exe
bun bench/scroll-range/check-captures.ts work/scroll-range/before.exe work/scroll-range/range.exe
```

`check-captures.ts` scrolls each executable to 1,440 px, captures the window and fails unless the two captures match byte for byte.

Compare `busyCpuPct` only between runs with about the same `busyFrames`. `ROWS=2000` measures a smaller list, `CELLS=scroll:cpu` the CPU renderer, and `--runtime node` or `--runtime txiki` builds the probe for another runtime.
