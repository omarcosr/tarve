# Reusing Markdown fence highlights

A Markdown source grown past the syntax cache's 96 fences is rendered again in full on each append. The native worker now reuses the highlight of every code block whose language, length and hash match the block at the same place in the previous rendering, and highlights only the rest.

`probe.tsx` starts with `MARKDOWN_BLOCKS` TypeScript fences (default 600) and appends `MARKDOWN_CHANGES` more (default 30), one every `MARKDOWN_PERIOD_MS` (default 0: each as soon as the last one shows). Every append waits for a frame whose retained text holds it.

## Run

Build the native library from a checkout of `main` and from this branch, then package the same probe with each:

```powershell
New-Item -ItemType Directory -Force work/markdown-perf | Out-Null
git worktree add --detach work/markdown-main main
$env:TARVE_NATIVE_PROFILE = 'release-dev'
Remove-Item Env:TARVE_PREBUILT_NATIVE -ErrorAction SilentlyContinue
foreach ($build in @(@{ name = 'main'; root = 'work/markdown-main' }, @{ name = 'branch'; root = '.' })) {
  $dll = Join-Path (Resolve-Path work/markdown-perf) "$($build.name).dll"
  Push-Location $build.root; bun scripts/build.ts --release --outfile $dll; Pop-Location
  $env:TARVE_PREBUILT_NATIVE = $dll
  bun scripts/build.ts --exe --entry bench/markdown-fence-reuse/probe.tsx --runtime bun --outfile "work/markdown-perf/$($build.name).exe"
}
Remove-Item Env:TARVE_PREBUILT_NATIVE

$env:HISTORY = '0'; $env:MINIMIZED = '0'; $env:CELLS = 'fences:cpu'; $env:RUNS = '3'
bun run bench:compare work/markdown-perf/main.exe work/markdown-perf/branch.exe
bun bench/markdown-fence-reuse/check-captures.ts work/markdown-perf/main.exe work/markdown-perf/branch.exe
```

`busyCpuMs` is the process CPU time over the appends, `busyMs` their wall time, `wsPeakMb` the peak working set, and `markdownMs` the p50, p95 and p99 from an append to its verified frame. `check-captures.ts` renders 128 fences and four appends with each executable and requires the top and bottom captures to match byte for byte.
