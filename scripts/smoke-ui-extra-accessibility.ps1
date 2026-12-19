# @tarve/ui-extra through Windows UI Automation, as a screen reader meets it: the RangeSlider's
# thumbs are sliders with their range, stepped by the keyboard and set through RangeValue as a
# screen reader sets them; the Autocomplete is a combo box
# that expands, whose suggestions are list items selected as the arrows move (focus staying in
# the field), whose count is announced through a live region, and whose Enter fills the field.
# Needs the keyboard focus (it types with SendKeys): run it with nothing else in the foreground.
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
$Types = [System.Windows.Automation.ControlType]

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

function Find-Element {
  param([System.Windows.Automation.AutomationElement]$Within, [string]$Name, [System.Windows.Automation.ControlType]$Type)
  $condition = New-Object System.Windows.Automation.AndCondition(
    (New-Object System.Windows.Automation.PropertyCondition($UIA::NameProperty, $Name)),
    (New-Object System.Windows.Automation.PropertyCondition($UIA::ControlTypeProperty, $Type)))
  return $Within.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Wait-Element {
  param([System.Windows.Automation.AutomationElement]$Within, [string]$Name, [System.Windows.Automation.ControlType]$Type)
  return Wait-Until -Message "'$Name' ($($Type.ProgrammaticName))" -Probe { Find-Element -Within $Within -Name $Name -Type $Type }
}

function Get-Pattern {
  param([System.Windows.Automation.AutomationElement]$Element, [System.Windows.Automation.AutomationPattern]$Pattern)
  $instance = $null
  if (-not $Element.TryGetCurrentPattern($Pattern, [ref]$instance)) {
    throw "ui-extra accessibility smoke failed: '$($Element.Current.Name)' has no $($Pattern.ProgrammaticName)"
  }
  return $instance
}

function Wait-Focus {
  param([string]$Name)
  try {
    return Wait-Until -Message "keyboard focus on '$Name'" -Probe {
      $current = $UIA::FocusedElement
      if ($current -and $current.Current.Name -eq $Name) { $current } else { $null }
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
    $element = Find-Element -Within $Within -Name $Name -Type $Types::Slider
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

$bun = (Get-Command bun -ErrorAction Stop).Source
$nativeDll = Join-Path $Root "native\target\debug\tarve_native.dll"
Assert-True (Test-Path -LiteralPath $nativeDll -PathType Leaf) "debug native DLL not found at '$nativeDll'; run 'bun run build:native' first"
$previousNative = $env:TARVE_NATIVE
$process = $null
try {
  $env:TARVE_NATIVE = $nativeDll
  $process = Start-Process -FilePath $bun -ArgumentList @("scripts\ui-extra-accessibility-app.tsx") -WorkingDirectory $Root -WindowStyle Hidden -PassThru
  $window = Wait-Until -Message "the smoke window" -TimeoutMs 30000 -Probe {
    $process.Refresh()
    if ($process.HasExited) { throw "the smoke app exited before showing its window (exit $($process.ExitCode))" }
    if ($process.MainWindowHandle -eq 0) { return $null }
    $candidate = $UIA::FromHandle([IntPtr]$process.MainWindowHandle)
    if ($candidate.Current.Name -eq "UI extra accessibility smoke") { $candidate } else { $null }
  }
  $window.SetFocus()
  $null = Wait-Until -Message "the window's keyboard focus" -Probe { if ($window.Current.HasKeyboardFocus) { $true } else { $null } }

  # RangeSlider: two sliders, each bounded by the other.
  $start = Wait-Element $window "Price minimum" $Types::Slider
  $null = Wait-Element $window "Price maximum" $Types::Slider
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
  $end = Find-Element $window "Price maximum" $Types::Slider
  ([System.Windows.Automation.RangeValuePattern](Get-Pattern $end ([System.Windows.Automation.RangeValuePattern]::Pattern))).SetValue(95)
  $null = Wait-Range $window "Price maximum" 95 80 100
  $start = Find-Element $window "Price minimum" $Types::Slider
  ([System.Windows.Automation.RangeValuePattern](Get-Pattern $start ([System.Windows.Automation.RangeValuePattern]::Pattern))).SetValue(42)
  $null = Wait-Range $window "Price minimum" 40 0 95
  $null = Wait-Range $window "Price maximum" 95 40 100

  # Autocomplete: a combo box with a list of suggestions.
  $recorder = New-Object TarveUiExtraSmoke.LiveRegionRecorder($window)
  try {
    $country = Wait-Element $window "Country" $Types::ComboBox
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
  $canada = Wait-Element $window "Canada" $Types::ListItem
  $selection = [System.Windows.Automation.SelectionItemPattern](Get-Pattern $canada ([System.Windows.Automation.SelectionItemPattern]::Pattern))
  Assert-True (-not $selection.Current.IsSelected) "no suggestion is selected before the arrows move"
  [System.Windows.Forms.SendKeys]::SendWait("{DOWN}")
  $null = Wait-Until -Message "Canada selected by Arrow Down" -Probe {
    $item = Find-Element $window "Canada" $Types::ListItem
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
  $null = Wait-Element $window "Chosen Canada" $Types::Text

  [ordered]@{
    result = "PASS"
    sliders = "Price minimum 20 in [0, 80] -> Right 25 -> End 80; Price maximum's minimum follows to 80; RangeValue.SetValue: maximum 95, minimum 42 -> 40 on the grid"
    combobox = "collapsed -> typed 'an' -> expanded -> Down selects Canada as the focused active descendant -> Enter fills, collapses"
    liveRegion = $heard
  } | ConvertTo-Json
}
finally {
  if ($null -ne $process) {
    if (-not $process.HasExited) { Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue }
    $process.Dispose()
  }
  if ($null -eq $previousNative) { Remove-Item Env:TARVE_NATIVE -ErrorAction SilentlyContinue } else { $env:TARVE_NATIVE = $previousNative }
}
