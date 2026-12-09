# DataGrid sort

## Reproduce

Build the app from the commit before the change and from this branch, using the same native DLL via `TARVE_PREBUILT_NATIVE`. Use `examples/bench/bench.tsx` as the entry in `scripts/build.ts --exe`, then compare the two executables:

```powershell
$env:HISTORY = '0'
$env:MINIMIZED = '0'
$env:RUNS = '3'
$env:CELLS = 'grid:auto,grid:cpu'
bun run bench:compare work/grid-before.exe work/grid-after.exe
bun test packages/core/src/desktop-controls.test.tsx packages/core/src/virtual-list-keys.test.tsx
```

To verify the order under each packaged runtime, use `bench/grid-collation/check-order.tsx` as the entry and run the resulting executable. The test uses each runtime's original string comparator as its reference.
