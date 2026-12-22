# @tarve/ui-extra through Windows UI Automation: the widgets of
# scripts/ui-extra-accessibility-app.tsx as a screen reader reads and drives them. The
# RangeSlider's thumbs are sliders with their range, stepped by the keyboard and set through
# RangeValue as a screen reader sets them; the Autocomplete is a combo box that expands, whose
# suggestions are list items selected as the arrows move (focus staying in the field), whose count
# is announced through a live region, and whose Enter fills the field; the Toolbar and the
# GridView are read and driven with real keys.
# Needs the keyboard focus (it types with SendKeys): run it with nothing else in the foreground.
# Needs the debug native library (bun run build:native).
#   bun run smoke:ui-extra-accessibility
param(
  [string]$Root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms

Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase -TypeDefinition @'
using System.Collections.Concurrent;
using System.Windows.Automation;

namespace TarveUiExtraSmoke {
  // UIA raises events on its own threads, where a PowerShell script block cannot run.
  public sealed class LiveRegionRecorder {
    public readonly ConcurrentQueue<string> Names = new ConcurrentQueue<string>();
    readonly AutomationElement root;
    readonly AutomationEventHandler handler;

    public LiveRegionRecorder(AutomationElement root) {
      this.root = root;
      handler = (sender, args) => {
        var element = sender as AutomationElement;
        if (element == null) return;
        try { Names.Enqueue(element.Current.Name); } catch (ElementNotAvailableException) {}
      };
      Automation.AddAutomationEventHandler(AutomationElementIdentifiers.LiveRegionChangedEvent, root, TreeScope.Subtree, handler);
    }

    public void Stop() {
      Automation.RemoveAutomationEventHandler(AutomationElementIdentifiers.LiveRegionChangedEvent, root, handler);
    }
  }
}
'@

$UIA = [System.Windows.Automation.AutomationElement]
$ControlType = [System.Windows.Automation.ControlType]

function Assert-True {
  param([bool]$Condition, [string]$Message)
  if (-not $Condition) { throw "ui-extra accessibility smoke failed: $Message" }
}

# UI Automation reads another process: its state is polled until it holds, up to a deadline.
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
    if (-not $Label) { $Label = $Element.Current.Name }
    throw "ui-extra accessibility smoke failed: '$Label' does not expose $($Pattern.ProgrammaticName)"
  }
  return $instance
}

function Wait-Focus {
  param([string]$Name)
  try {
    return Wait-Until -Message "UIA focus on '$Name'" -Probe {
      $current = $UIA::FocusedElement
      if ($current -and $current.Current.Name -eq $Name -and $current.Current.ProcessId -eq $process.Id) { $current } else { $null }
    }
  } catch {
    $current = $UIA::FocusedElement
    $seen = if ($current) { "'$($current.Current.Name)' ($($current.Current.ControlType.ProgrammaticName))" } else { "nothing" }
    throw "$($_.Exception.Message); focus is on $seen"
  }
}

function Wait-Range {
  param([System.Windows.Automation.AutomationElement]$Within, [string]$Name, [double]$Value, [double]$Minimum, [double]$Maximum)
  return Wait-Until -Message "'$Name' at $Value in [$Minimum, $Maximum]" -Probe {
    $element = Find-ByNameAndType -RootElement $Within -Name $Name -Type $ControlType::Slider
    if (-not $element) { return $null }
    $range = ([System.Windows.Automation.RangeValuePattern](Get-Pattern $element ([System.Windows.Automation.RangeValuePattern]::Pattern))).Current
    if ($range.Value -eq $Value -and $range.Minimum -eq $Minimum -and $range.Maximum -eq $Maximum) { $range } else { $null }
  }
}

function Wait-Expanded {
  param([System.Windows.Automation.AutomationElement]$Element, [System.Windows.Automation.ExpandCollapseState]$State)
  return Wait-Until -Message "'$($Element.Current.Name)' $State" -Probe {
    $pattern = [System.Windows.Automation.ExpandCollapsePattern](Get-Pattern $Element ([System.Windows.Automation.ExpandCollapsePattern]::Pattern))
    if ($pattern.Current.ExpandCollapseState -eq $State) { $true } else { $null }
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
$nativeBin = Join-Path $Root "native\bin"
$nativeCurrent = Join-Path $nativeBin "current.json"
Assert-True (Test-Path -LiteralPath $nativeCurrent -PathType Leaf) "no debug native library in '$nativeBin'; run 'bun run build:native' first"
$nativeDll = Join-Path $nativeBin (Get-Content -Raw -LiteralPath $nativeCurrent | ConvertFrom-Json).library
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
      $candidate = $UIA::FromHandle([IntPtr]$handle)
      if ($candidate -and $candidate.Current.Name -eq "Tarve UI Extra Accessibility Smoke") { $candidate } else { $null }
    } catch { $null }
  }
  $window.SetFocus()
  $null = Wait-Until -Message "the window's keyboard focus" -Probe { if ($window.Current.HasKeyboardFocus) { $window } else { $null } }

  # RangeSlider: two sliders, each bounded by the other.
  $start = Wait-ByNameAndType $window "Price minimum" $ControlType::Slider
  $null = Wait-ByNameAndType $window "Price maximum" $ControlType::Slider
  $null = Wait-Range $window "Price minimum" 20 0 80
  $null = Wait-Range $window "Price maximum" 80 20 100
  $start.SetFocus()
  $null = Wait-Focus "Price minimum"
  [System.Windows.Forms.SendKeys]::SendWait("{RIGHT}")
  $null = Wait-Range $window "Price minimum" 25 0 80
  [System.Windows.Forms.SendKeys]::SendWait("{END}")
  $null = Wait-Range $window "Price minimum" 80 0 80
  $null = Wait-Range $window "Price maximum" 80 80 100
  # A screen reader sets a value: it reaches the app, which keeps it on the step grid and in bounds.
  $end = Find-ByNameAndType $window "Price maximum" $ControlType::Slider
  ([System.Windows.Automation.RangeValuePattern](Get-Pattern $end ([System.Windows.Automation.RangeValuePattern]::Pattern))).SetValue(95)
  $null = Wait-Range $window "Price maximum" 95 80 100
  $start = Find-ByNameAndType $window "Price minimum" $ControlType::Slider
  ([System.Windows.Automation.RangeValuePattern](Get-Pattern $start ([System.Windows.Automation.RangeValuePattern]::Pattern))).SetValue(42)
  $null = Wait-Range $window "Price minimum" 40 0 95
  $null = Wait-Range $window "Price maximum" 95 40 100

  # Autocomplete: a combo box with a list of suggestions.
  $recorder = New-Object TarveUiExtraSmoke.LiveRegionRecorder($window)
  try {
    $country = Wait-ByNameAndType $window "Country" $ControlType::ComboBox
    $null = Wait-Expanded $country ([System.Windows.Automation.ExpandCollapseState]::Collapsed)
    $country.SetFocus()
    $null = Wait-Focus "Country"
    [System.Windows.Forms.SendKeys]::SendWait("an")
    $null = Wait-Expanded $country ([System.Windows.Automation.ExpandCollapseState]::Expanded)
    # "an": Canada, Finland, France, Germany and Japan.
    $heard = Wait-Until -Message "the live region announcing 5 suggestions" -Probe {
      $names = @($recorder.Names.ToArray())
      if ($names -contains "5 suggestions") { ,$names } else { $null }
    }
  } finally {
    $recorder.Stop()
  }
  $canada = Wait-ByNameAndType $window "Canada" $ControlType::ListItem
  $selection = [System.Windows.Automation.SelectionItemPattern](Get-Pattern $canada ([System.Windows.Automation.SelectionItemPattern]::Pattern))
  Assert-True (-not $selection.Current.IsSelected) "no suggestion is selected before the arrows move"
  [System.Windows.Forms.SendKeys]::SendWait("{DOWN}")
  $null = Wait-Until -Message "Canada selected by Arrow Down" -Probe {
    $item = Find-ByNameAndType $window "Canada" $ControlType::ListItem
    if ($item -and ([System.Windows.Automation.SelectionItemPattern](Get-Pattern $item ([System.Windows.Automation.SelectionItemPattern]::Pattern))).Current.IsSelected) { $true } else { $null }
  }
  # The field's active descendant is what UI Automation reports as focused; the keys still go to the field.
  $null = Wait-Focus "Canada"
  [System.Windows.Forms.SendKeys]::SendWait("{ENTER}")
  $null = Wait-Expanded $country ([System.Windows.Automation.ExpandCollapseState]::Collapsed)
  $null = Wait-Until -Message "the field holding Canada" -Probe {
    $value = ([System.Windows.Automation.ValuePattern](Get-Pattern $country ([System.Windows.Automation.ValuePattern]::Pattern))).Current.Value
    if ($value -eq "Canada") { $true } else { $null }
  }
  $null = Wait-Text -RootElement $window -Name "Chosen Canada"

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

  [ordered]@{
    result = "PASS"
    sliders = "Price minimum 20 in [0, 80] -> Right 25 -> End 80; Price maximum's minimum follows to 80; RangeValue.SetValue: maximum 95, minimum 42 -> 40 on the grid"
    combobox = "collapsed -> typed 'an' -> expanded -> Down selects Canada as the focused active descendant -> Enter fills, collapses"
    liveRegion = $heard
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
