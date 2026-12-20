# DataGrid frozen columns

`scroll.tsx` scrolls a 100,000-row `DataGrid` with wheel turns at 60 a second, 240 down then up, then 120 sideways, and prints the frame phases of each run (`app.stats()`). With `FROZEN=1` its first and last columns are frozen, so the grid scrolls sideways under them and its header sticks to the top inside the scroll; with `FROZEN=0` the same columns use none of the column features.

## Reproduce

From the repository root, after `bun run build:native`, on a machine with a display:

```powershell
foreach ($frozen in '0', '1') { $env:FROZEN = $frozen; bun bench/grid-frozen/scroll.tsx }
```

`ROWS` changes the row count and `R=cpu` the renderer. Compare `frameMs`, `layoutMs` and `paintMs` (p50, p95, p99) of the two runs on the same machine; `busyFrames` counts the frames each run presented.
