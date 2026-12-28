# Copies rust/, native/, packages/ (and the root configs cargo and bun read) from this checkout into
# -Frozen (default $env:TEMP\tarve-parity-frozen), regenerates the parity modules there from the
# copied sources (a stale generated file is refreshed, never run), then checks `-p tarve` there; on
# a failure copies again (up to 4 times). Writes the copy time of the green copy to FROZEN.txt, and
# what it holds to MANIFEST.json (manifest.ts).
#   powershell -File rust/parity/run/freeze.ps1 [-Frozen <folder>]   (full-run.ps1 runs it first)
param([string]$Frozen = (Join-Path $env:TEMP 'tarve-parity-frozen'))
$live = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$frozen = $Frozen
$log = Join-Path $env:TEMP 'freeze'
$env:TARVE_NODE_MODULES = "$live\node_modules"
$env:NODE_PATH = "$live\node_modules"
# Besides the trees, a correct run reads from the copy: tsconfig.json (Bun compiles the fixtures'
# JSX with jsxImportSource @tarve/core and maps @tarve/* to packages/ through it, and the generator's
# type check extends it), package.json ("type": "module", the workspaces) and bunfig.toml (where Bun
# would take a JSX runtime from too). typescript 7 is read in place from TARVE_NODE_MODULES.
$needed = 'rust\Cargo.toml', 'rust\Cargo.lock', 'native\Cargo.toml', 'native\Cargo.lock', '.cargo\config.toml', 'packages\core\src\jsx-runtime.ts', 'tsconfig.json', 'package.json', 'bunfig.toml'
for ($attempt = 1; $attempt -le 4; $attempt++) {
  $copied = Get-Date
  foreach ($dir in 'rust', 'native', 'packages', '.cargo') {
    robocopy "$live\$dir" "$frozen\$dir" /MIR /XD target node_modules .git "$live\rust\parity\out" /NFL /NDL /NJH /NJS /NP /R:2 /W:1 | Out-Null
    if ($LASTEXITCODE -ge 8) { "robocopy $dir failed: $LASTEXITCODE"; exit 1 }
  }
  foreach ($file in 'tsconfig.json', 'package.json', 'bunfig.toml') { Copy-Item "$live\$file" "$frozen\$file" -Force }
  $missing = @($needed | Where-Object { -not (Test-Path "$live\$_") -or -not (Test-Path "$frozen\$_") -or (Get-FileHash "$frozen\$_").Hash -ne (Get-FileHash "$live\$_").Hash })
  if (-not (Test-Path "$env:TARVE_NODE_MODULES\typescript\package.json")) { $missing += "$env:TARVE_NODE_MODULES\typescript" }
  if ($missing) { "not in $frozen as in ${live}: $($missing -join ', ') (a correct run reads them)"; exit 1 }
  Push-Location $frozen
  $output = @(bun rust/parity/generate.ts 2>&1 | ForEach-Object { "$_" })
  $generateCode = $LASTEXITCODE
  $generated = $output | Select-Object -Last 1
  if ($generateCode -ne 0) { $output }
  if ($generateCode -eq 0) { cmd /c "cargo check --manifest-path rust/Cargo.toml -p tarve > `"$log-check-$attempt.log`" 2>&1" }
  $code = if ($generateCode -ne 0) { $generateCode } else { $LASTEXITCODE }
  Pop-Location
  "attempt $attempt copied $($copied.ToString('yyyy-MM-dd HH:mm:ss')); generate: $generated (exit $generateCode); check exit $code"
  if ($code -eq 0) {
    Set-Content "$frozen\FROZEN.txt" "Copied from $live at $($copied.ToString('yyyy-MM-dd HH:mm:ss zzz')); generate.ts there: $generated; cargo check -p tarve green."
    # What this copy holds, beside the copy before it: `bun manifest.ts changed` names what to run again.
    if (Test-Path "$frozen\MANIFEST.json") { Move-Item "$frozen\MANIFEST.json" "$frozen\MANIFEST-before.json" -Force }
    Push-Location $frozen; bun "$PSScriptRoot\manifest.ts" write "$frozen\MANIFEST.json"; Pop-Location
    exit 0
  }
}
exit 1
