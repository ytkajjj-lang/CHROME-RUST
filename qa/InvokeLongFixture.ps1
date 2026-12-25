param([Parameter(Mandatory=$true)][long]$RootHandle,[Parameter(Mandatory=$true)][uint32]$OwnerPid,[ValidateSet('a','b')][string]$Which)
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Windows UI Automation required.' }
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
function Find-Owned([string]$Name,$Type) {
    $root=[System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$RootHandle)
    if (!$root -or $root.Current.ProcessId -ne $OwnerPid -or $root.Current.NativeWindowHandle -ne $RootHandle -or $root.Current.ClassName -ne 'ChromeRustHostWindow') { throw 'Unexpected UIA host.' }
    $conditions=[System.Windows.Automation.Condition[]]@(
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,$Name),
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,$Type))
    $found=$root.FindAll([System.Windows.Automation.TreeScope]::Descendants,[System.Windows.Automation.AndCondition]::new($conditions))
    $visible=@(foreach($entry in $found){if($entry.Current.ProcessId -eq $OwnerPid -and !$entry.Current.IsOffscreen -and $entry.Current.IsEnabled){$entry}})
    if($visible.Count -ne 1){throw "Expected one visible owned fixture control: $Name"}
    return $visible[0]
}
$field=Find-Owned 'Fixture form marker' ([System.Windows.Automation.ControlType]::Edit)
$pattern=$null
if(!$field.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern,[ref]$pattern)){throw 'Fixture form has no native ValuePattern.'}
([System.Windows.Automation.ValuePattern]$pattern).SetValue('fixture-mark-'+$Which)
$button=Find-Owned 'Scroll fixture article' ([System.Windows.Automation.ControlType]::Button)
$pattern=$null
if(!$button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern,[ref]$pattern)){throw 'Fixture scroll has no native InvokePattern.'}
([System.Windows.Automation.InvokePattern]$pattern).Invoke()
Write-Host 'Owned UIA form value and trusted fixture scroll action requested; server proof required.'
