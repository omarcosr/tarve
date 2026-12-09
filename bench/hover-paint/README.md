# Hover-local repainting

Hover marks only the nodes entering or leaving the hovered, hover-styled and group-hovered sets; the retained painter repaints their subtrees and reuses the rest. A changed node the painter does not retain (a scroll, a title bar, the window, a node in motion) repaints the frame whole, since its children would otherwise keep last frame's inherited colour, decoration or opacity.

`probe.tsx` scenes (`SCENE`): `dashboard`, `small` (group hover), `settings`, `files` (a long list in a scroll), `scroll` (the pointer crosses into a hover-styled scroll whose rows inherit its colour and opacity) and `glass` (tiles beside a glass bar, inside what its blur reads, and a plain `backdropBlur` at fractional offsets over tile edges). `R` picks the renderer.

## Reproduce

Build the probe once against `main` and once against this branch, then check that both give the same final frames with the CPU and D3D11 damage checks on, and compare them:

```powershell
$env:TARVE_NATIVE_PROFILE = 'release-dev'
New-Item -ItemType Directory -Force work/hover-perf | Out-Null
git worktree add --detach work/hover-perf/main-src main
foreach ($side in 'main', 'branch') {
  $root = if ($side -eq 'main') { 'work/hover-perf/main-src' } else { '.' }
  $dll = Join-Path (New-Item -ItemType Directory -Force "work/hover-perf/$side").FullName tarve_native.dll
  Remove-Item Env:TARVE_PREBUILT_NATIVE -ErrorAction SilentlyContinue
  Push-Location $root; bun install; bun scripts/build.ts --release --outfile $dll; Pop-Location
  $env:TARVE_PREBUILT_NATIVE = $dll
  bun scripts/build.ts --exe --entry bench/hover-paint/probe.tsx --runtime bun --outfile "work/hover-perf/$side.exe"
}
bun bench/hover-paint/check-captures.ts work/hover-perf/main.exe work/hover-perf/branch.exe
$env:HISTORY = '0'
$env:MINIMIZED = '0'
$env:HOVER_PERIOD = '17'
$env:HOVER_SAMPLES = '150'
$env:CELLS = 'dashboard:auto,dashboard:cpu,settings:auto,settings:cpu,files:auto,files:cpu,scroll:auto,scroll:cpu,glass:auto'
bun run bench:compare work/hover-perf/main.exe work/hover-perf/branch.exe
```

`HOVER_PERIOD=0` moves the pointer as fast as frames come instead of every 17 ms.
