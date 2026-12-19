# @tarve/ui-extra through Windows UI Automation: the Toolbar and the GridView of
# scripts/ui-extra-accessibility-app.tsx as a screen reader reads and drives them, with real keys
# (the window must hold the foreground). Needs the debug native library (bun run build:native).
param(
  [string]$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms

$ControlType = [System.Windows.Automation.ControlType]

function Assert-True {
  param([bool]$Condition, [string]$Message)
  if (-not $Condition) { throw "ui-extra accessibility smoke failed: $Message" }
}

function Wait-Until {
  param([scriptblock]$Probe, [string]$Message, [int]$TimeoutMs = 8000)
  $deadline = [DateTime]::UtcNow.AddMilliseconds($TimeoutMs)
  do {
    $result = & $Probe
    if ($null -ne $result) { return $result }
    Start-Sleep -Milliseconds 80
  } while ([DateTime]::UtcNow -lt $deadline)
  throw "ui-extra accessibility smoke timed out: $Message"
}

function Find-ByNameAndType {
  param([System.Windows.Automation.AutomationElement]$RootElement, [string]$Name, [System.Windows.Automation.ControlType]$Type)
  $condition = New-Object System.Windows.Automation.AndCondition(
    (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)),
    (New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type))
  )
  return $RootElement.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Wait-ByNameAndType {
  param([System.Windows.Automation.AutomationElement]$RootElement, [string]$Name, [System.Windows.Automation.ControlType]$Type)
  return Wait-Until -Message "'$Name' ($($Type.ProgrammaticName))" -Probe { Find-ByNameAndType -RootElement $RootElement -Name $Name -Type $Type }
}

function Find-AllOfType {
  param([System.Windows.Automation.AutomationElement]$RootElement, [System.Windows.Automation.ControlType]$Type)
  $condition = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
  return @($RootElement.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition))
}

function Get-Pattern {
  param([System.Windows.Automation.AutomationElement]$Element, [System.Windows.Automation.AutomationPattern]$Pattern, [string]$Label)
  $instance = $null
  if (-not $Element.TryGetCurrentPattern($Pattern, [ref]$instance)) {
    throw "ui-extra accessibility smoke failed: '$Label' does not expose $($Pattern.ProgrammaticName)"
  }
  return $instance
}

function Wait-Focus {
  param([string]$Name)
  return Wait-Until -Message "UIA focus on '$Name'" -Probe {
    $current = [System.Windows.Automation.AutomationElement]::FocusedElement
    if ($current -and $current.Current.Name -eq $Name -and $current.Current.ProcessId -eq $process.Id) { $current } else { $null }
  }
}

function Wait-Text {
  param([System.Windows.Automation.AutomationElement]$RootElement, [string]$Name)
  return Wait-Until -Message "text '$Name'" -Probe { Find-ByNameAndType -RootElement $RootElement -Name $Name -Type $ControlType::Text }
}

function Send-Key {
  param([string]$Keys)
  [System.Windows.Forms.SendKeys]::SendWait($Keys)
}

$bunCommand = Get-Command bun.exe -ErrorAction SilentlyContinue
if (-not $bunCommand) { $bunCommand = Get-Command bun -ErrorAction Stop }
$entry = Join-Path $Root "scripts\ui-extra-accessibility-app.tsx"
$nativeDll = Join-Path $Root "native\target\debug\tarve_native.dll"
Assert-True (Test-Path -LiteralPath $nativeDll -PathType Leaf) "debug native DLL not found at '$nativeDll'; run 'bun run build:native' first"
$previousNative = $env:TARVE_NATIVE
$process = $null

try {
  $env:TARVE_NATIVE = $nativeDll
  $process = Start-Process -FilePath $bunCommand.Source -ArgumentList @($entry) -WorkingDirectory $Root -WindowStyle Hidden -PassThru
  $window = Wait-Until -TimeoutMs 30000 -Message "the smoke app's window" -Probe {
    $process.Refresh()
    if ($process.HasExited) { throw "The smoke app exited before showing its window (exit $($process.ExitCode))" }
    $handle = $process.MainWindowHandle
    if ($handle -eq 0) { return $null }
    try {
      $candidate = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$handle)
      if ($candidate -and $candidate.Current.Name -eq "Tarve UI Extra Accessibility Smoke") { $candidate } else { $null }
    } catch { $null }
  }
  $window.SetFocus()
  $null = Wait-Until -Message "the window's keyboard focus" -Probe { if ($window.Current.HasKeyboardFocus) { $window } else { $null } }

  # Toolbar: its role and name, a labelled group, a separator, toggle, menu and split buttons.
  $toolbar = Wait-ByNameAndType -RootElement $window -Name "Formatting" -Type $ControlType::ToolBar
  $null = Wait-ByNameAndType -RootElement $toolbar -Name "Text style" -Type $ControlType::Group
  Assert-True (@(Find-AllOfType -RootElement $toolbar -Type $ControlType::Separator).Count -ge 1) "the toolbar's separator must be a Separator"
  $bold = Wait-ByNameAndType -RootElement $toolbar -Name "Bold" -Type $ControlType::Button
  $boldToggle = [System.Windows.Automation.TogglePattern](Get-Pattern -Element $bold -Pattern ([System.Windows.Automation.TogglePattern]::Pattern) -Label "Bold")
  Assert-True ($boldToggle.Current.ToggleState -eq [System.Windows.Automation.ToggleState]::Off) "Bold must start not pressed"
  $boldToggle.Toggle()
  $null = Wait-Until -Message "Bold pressed through TogglePattern" -Probe {
    $current = Find-ByNameAndType -RootElement $toolbar -Name "Bold" -Type $ControlType::Button
    $pattern = $null
    if ($current -and $current.TryGetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern, [ref]$pattern) -and ([System.Windows.Automation.TogglePattern]$pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On) { $current } else { $null }
  }

  $undo = Wait-ByNameAndType -RootElement $toolbar -Name "Undo" -Type $ControlType::Button
  ([System.Windows.Automation.InvokePattern](Get-Pattern -Element $undo -Pattern ([System.Windows.Automation.InvokePattern]::Pattern) -Label "Undo")).Invoke()
  $null = Wait-Text -RootElement $window -Name "Undo pressed"

  $insert = Wait-ByNameAndType -RootElement $toolbar -Name "Insert" -Type $ControlType::Button
  $insertState = [System.Windows.Automation.ExpandCollapsePattern](Get-Pattern -Element $insert -Pattern ([System.Windows.Automation.ExpandCollapsePattern]::Pattern) -Label "Insert")
  Assert-True ($insertState.Current.ExpandCollapseState -eq [System.Windows.Automation.ExpandCollapseState]::Collapsed) "the Insert menu button must start collapsed"
  $null = Wait-ByNameAndType -RootElement $toolbar -Name "More options for Save" -Type $ControlType::Button

  # Roving focus with real keys: the arrows move between the toolbar's controls.
  $bold.SetFocus()
  $null = Wait-Focus -Name "Bold"
  Send-Key "{RIGHT}"
  $null = Wait-Focus -Name "Italic"
  Send-Key "{RIGHT}"
  $null = Wait-Focus -Name "Undo"
  Send-Key "{RIGHT}"
  $null = Wait-Focus -Name "Insert"
  # A menu button opens on ArrowDown with its first item focused; Escape gives focus back.
  Send-Key "{DOWN}"
  $menu = Wait-ByNameAndType -RootElement $window -Name "Insert" -Type $ControlType::Menu
  $null = Wait-ByNameAndType -RootElement $menu -Name "Table" -Type $ControlType::MenuItem
  $null = Wait-Focus -Name "Image"
  Send-Key "{DOWN}"
  $null = Wait-Focus -Name "Table"
  Send-Key "{ENTER}"
  $null = Wait-Text -RootElement $window -Name "Inserted table"
  $null = Wait-Focus -Name "Insert"

  # GridView: a multiselectable DataGrid of 100,000 items with only the rows in view mounted.
  $grid = Wait-ByNameAndType -RootElement $window -Name "Photos" -Type $ControlType::DataGrid
  $selection = [System.Windows.Automation.SelectionPattern](Get-Pattern -Element $grid -Pattern ([System.Windows.Automation.SelectionPattern]::Pattern) -Label "Photos")
  Assert-True $selection.Current.CanSelectMultiple "the grid must publish CanSelectMultiple"
  $photo1 = Wait-ByNameAndType -RootElement $grid -Name "Photo 1" -Type $ControlType::DataItem
  $photo1Item = [System.Windows.Automation.SelectionItemPattern](Get-Pattern -Element $photo1 -Pattern ([System.Windows.Automation.SelectionItemPattern]::Pattern) -Label "Photo 1")
  Assert-True $photo1Item.Current.IsSelected "Photo 1 must publish IsSelected=true"
  $photo0 = Wait-ByNameAndType -RootElement $grid -Name "Photo 0" -Type $ControlType::DataItem
  Assert-True (-not ([System.Windows.Automation.SelectionItemPattern](Get-Pattern -Element $photo0 -Pattern ([System.Windows.Automation.SelectionItemPattern]::Pattern) -Label "Photo 0")).Current.IsSelected) "Photo 0 must publish IsSelected=false"
  $cells = @(Find-AllOfType -RootElement $grid -Type $ControlType::DataItem | Where-Object { $_.Current.Name -like "Photo *" })
  Assert-True ($cells.Count -gt 0 -and $cells.Count -lt 400) "the grid must mount only the items near its viewport (found $($cells.Count))"
  Assert-True ($null -eq (Find-ByNameAndType -RootElement $grid -Name "Photo 99999" -Type $ControlType::DataItem)) "the last item must not be mounted before it is scrolled to"

  # Keyboard: focus lands on the active item (aria-activedescendant); arrows, Space and Ctrl+End move and select.
  $grid.SetFocus()
  $null = Wait-Focus -Name "Photo 0"
  Send-Key "{RIGHT}"
  $null = Wait-Focus -Name "Photo 1"
  Send-Key " "
  $null = Wait-Until -Message "Space toggling Photo 1 off" -Probe {
    $cell = Find-ByNameAndType -RootElement $grid -Name "Photo 1" -Type $ControlType::DataItem
    $pattern = $null
    if ($cell -and $cell.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$pattern) -and -not ([System.Windows.Automation.SelectionItemPattern]$pattern).Current.IsSelected) { $cell } else { $null }
  }
  Send-Key "^{END}"
  $last = Wait-Focus -Name "Photo 99999"
  Assert-True ($last.Current.ControlType -eq $ControlType::DataItem) "the last item must be a DataItem"
  Send-Key "{ENTER}"
  $null = Wait-Text -RootElement $window -Name "Opened Photo 99999"

  [pscustomobject]@{
    result = "PASS"
    toolbar = "ToolBar 'Formatting': group, separator, toggle (TogglePattern), menu (ExpandCollapse), split; arrows rove"
    menu = "ArrowDown opens on the first item, Enter chooses and gives focus back"
    grid = "DataGrid 'Photos': CanSelectMultiple, $($cells.Count) of 100000 items mounted, focus follows aria-activedescendant to Photo 99999"
  } | ConvertTo-Json
}
finally {
  if ($null -ne $process) {
    if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue }
    $process.Dispose()
  }
  if ($null -eq $previousNative) { Remove-Item Env:TARVE_NATIVE -ErrorAction SilentlyContinue } else { $env:TARVE_NATIVE = $previousNative }
}
