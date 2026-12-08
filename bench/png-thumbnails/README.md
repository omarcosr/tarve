# Scanline PNG thumbnails

A PNG drawn smaller than it is decodes row by row: each row is added to the thumbnail's pixel blocks as it arrives, so the full-size bitmap never exists (`native/src/tree/image_decode/png_rows.rs`). The pixels are those of the full decode and shrink, byte for byte. Interlaced, animated and grayscale PNGs keep the full decode.

`probe.tsx` draws one fixture at 160 × 160 for `bench:compare`; `check-captures.ts` checks that two builds draw the same pixels. On the test machine, a 4,096 × 4,096 16-bit RGBA PNG peaked at 251 MiB with the full decode and 59 MiB by rows, with identical captures.

## Reproduce

From the repository root, against a build of `main` (fixtures and builds go to `work/png-perf`):

```powershell
bun bench/png-thumbnails/make-fixtures.ts
$env:TARVE_NATIVE_PROFILE = 'release-dev'
git worktree add --detach work/png-perf/main main
bun work/png-perf/main/scripts/build.ts --release --outfile work/png-perf/main.dll
bun scripts/build.ts --release --outfile work/png-perf/rows.dll
foreach ($build in 'main', 'rows') {
  $env:TARVE_PREBUILT_NATIVE = (Resolve-Path "work/png-perf/$build.dll").Path
  bun scripts/build.ts --exe --entry bench/png-thumbnails/probe.tsx --runtime bun --outfile "work/png-perf/png-$build.exe"
}
Remove-Item Env:TARVE_PREBUILT_NATIVE

$env:HISTORY = '0'; $env:MINIMIZED = '0'; $env:CELLS = 'png8:cpu,png16:cpu'
bun run bench:compare work/png-perf/png-main.exe work/png-perf/png-rows.exe
bun bench/png-thumbnails/check-captures.ts work/png-perf/png-main.exe work/png-perf/png-rows.exe
git worktree remove work/png-perf/main
```
