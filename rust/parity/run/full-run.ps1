# The full run on the final state: this checkout frozen into -Frozen (freeze.ps1: copied,
# regenerated, `cargo check -p tarve` green), then there with the frozen copy's own harness, one
# after another (batches under 6 GB of memory: TABLE_MEMORY_GB, MATRIX_MEMORY_GB): the static
# fixtures with the reactive check and its absent cases (static-driver.ts), the
# style and class matrix with its reactive cases (matrix-driver.ts), the event check
# (events-driver.ts); then one table of all four (full-table.ts -> rust/parity/out/<Name>\TABLE.md
# and failures.tsv).
#   powershell -File rust/parity/run/full-run.ps1 [-Name full-MMdd-HHmm] [-Frozen <folder>] [-NoFreeze] [-Fixtures Button,div,rows] [-Checks static,matrix,events]
param(
  [string]$Name = "full-$((Get-Date).ToString('MMdd-HHmm'))",
  [string]$Frozen = (Join-Path $env:TEMP 'tarve-parity-frozen'),
  [switch]$NoFreeze,
  [string]$Fixtures = "",
  [string]$Checks = "static,matrix,events"
)
$live = (Resolve-Path "$PSScriptRoot\..\..\..").Path
$frozen = $Frozen
$here = "$frozen\rust\parity\run"
$env:TARVE_NODE_MODULES = "$live\node_modules"
$env:NODE_PATH = "$live\node_modules"
$out = "$live\rust\parity\out\$Name"
if (Test-Path $out) { "$out exists: give another -Name"; exit 1 }
New-Item -ItemType Directory -Force $out | Out-Null
$started = Get-Date
if (-not $NoFreeze) {
  powershell -NoProfile -ExecutionPolicy Bypass -File "$PSScriptRoot\freeze.ps1" -Frozen $frozen | Tee-Object -FilePath "$out\freeze.log"
  if ($LASTEXITCODE) { "freeze failed: $out\freeze.log"; exit 1 }
}
$wanted = $Checks.Split(',') | ForEach-Object { $_.Trim() }
$env:FULL_FIXTURES = $Fixtures
Push-Location $frozen
try {
  # A run on part of the fixtures: each check takes those it has (its index's `/// Name` lines).
  function Among([string]$index) {
    $names = Get-Content $index | Select-String '^\s*/// (.+)$' | ForEach-Object { $_.Matches[0].Groups[1].Value.Trim() }
    ($Fixtures.Split(',') | ForEach-Object { $_.Trim() } | Where-Object { $_ -in $names }) -join ','
  }
  function Run([string]$check, [string]$variable, [string]$index, [string]$driver) {
    if ($check -notin $wanted) { return }
    Remove-Item "Env:$variable" -ErrorAction SilentlyContinue
    if ($Fixtures) {
      $chosen = Among $index
      if (-not $chosen) { "${check}: none of the fixtures named is one of its"; return }
      Set-Item "Env:$variable" $chosen
    }
    cmd /c "bun `"$here\$driver`" > `"$out\$check.log`" 2>&1"
    "${check}: exit $LASTEXITCODE ($(((Get-Date) - $started).TotalMinutes.ToString('0')) min so far)"
  }
  $env:TABLE_OUT = "$out\static"; $env:TABLE_FEATURES = 'reactive,absent'; $env:TABLE_MEMORY_GB = '6'
  Run 'static' 'TABLE_FIXTURES' 'rust/parity/src/fixtures/mod.rs' 'static-driver.ts'
  $env:MATRIX_OUT = "$out\matrix"; $env:MATRIX_MEMORY_GB = '6'
  Run 'matrix' 'MATRIX_FIXTURES' 'rust/parity/src/matrix/mod.rs' 'matrix-driver.ts'
  $env:EVENTS_OUT = "$out\events"
  Run 'events' 'EVENTS_FIXTURES' 'rust/parity/src/events/mod.rs' 'events-driver.ts'
  bun "$here\full-table.ts" $out
  if ($LASTEXITCODE) { "full-table.ts failed"; exit 1 }
} finally { Pop-Location }
