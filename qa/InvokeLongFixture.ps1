param(
    [Parameter(Mandatory=$true)][long]$RootHandle,
    [Parameter(Mandatory=$true)][uint32]$OwnerPid,
    [ValidateSet('a','b')][string]$Which,
    [int]$TimeoutSeconds=12
)
# The renderer accessibility tree is asynchronous; a JavaScript receipt is
# not proof that its accessible form and button have been published yet.
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Hosted Windows fixture UIA only.' }
if ($TimeoutSeconds -lt 5 -or $TimeoutSeconds -gt 15) { throw 'Invalid fixture UIA timeout.' }
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs')
$page=$Which.ToUpperInvariant()
function Check-Root {
    [ChromeRustQaWin32]::ValidateRoot([IntPtr]$RootHandle,$OwnerPid)
    $root=[System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$RootHandle)
    if (!$root -or $root.Current.ProcessId -ne $OwnerPid -or $root.Current.NativeWindowHandle -ne $RootHandle -or $root.Current.ClassName -ne 'ChromeRustHostWindow') { throw 'Unexpected UIA host ownership/class.' }
    return $root
}
function Find-Owned([string]$Name,$ControlType,$PatternId) {
    $nameCondition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,$Name)
    $typeCondition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,$ControlType)
    $conditions=[System.Windows.Automation.Condition[]]@($nameCondition,$typeCondition)
    $condition=[System.Windows.Automation.AndCondition]::new($conditions)
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    $last='No exact fixture control exposed.'
    Write-Host "Waiting for exact owned UIA control: $Name"
    while((Get-Date) -lt $deadline) {
        try {
            $root=Check-Root
            $found=$root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition)
            if ($found.Count -gt 1) { throw "Ambiguous exact fixture control: $Name" }
            if ($found.Count -eq 1) {
                $item=$found[0]
                if ($item.Current.ProcessId -ne $OwnerPid -or $item.Current.Name -cne $Name -or $item.Current.ControlType.Id -ne $ControlType.Id) { throw "Unexpected UIA ownership/name/type: $Name" }
                $enabled=$item.Current.IsEnabled
                $offscreen=$item.Current.IsOffscreen
                $last="Exact control observed; enabled=$enabled, offscreen=$offscreen."
                if ($enabled -and !$offscreen) {
                    $pattern=$null
                    if ($item.TryGetCurrentPattern($PatternId,[ref]$pattern)) {
                        Write-Host "Exact owned visible UIA control and required pattern found: $Name"
                        return [pscustomobject]@{Element=$item;Pattern=$pattern}
                    }
                    $last+=' Required native pattern not exposed yet.'
                }
            } else {
                $named=$root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$nameCondition)
                $last="Exact name matches=$($named.Count), expected control type matches=0."
                if ($named.Count -eq 1 -and $named[0].Current.ProcessId -eq $OwnerPid) {
                    $last+=" Actual control type=$($named[0].Current.ControlType.ProgrammaticName)."
                }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            $last='Renderer accessibility element unavailable during commit.'
        }
        Start-Sleep -Milliseconds 200
    }
    throw "Owned fixture accessibility not observed: $Name. $last No simulated input fallback."
}
$phase='form discovery'
try {
    $field=Find-Owned "Fixture $page form marker" ([System.Windows.Automation.ControlType]::Edit) ([System.Windows.Automation.ValuePattern]::Pattern)
    $phase='native form SetValue'
    $null=Check-Root
    ([System.Windows.Automation.ValuePattern]$field.Pattern).SetValue('fixture-mark-'+$Which)
    Write-Host 'Native fixture form SetValue returned; server marker proof still required.'
    $phase='scroll button discovery'
    $button=Find-Owned "Scroll fixture article $page" ([System.Windows.Automation.ControlType]::Button) ([System.Windows.Automation.InvokePattern]::Pattern)
    $phase='native scroll Invoke'
    $null=Check-Root
    ([System.Windows.Automation.InvokePattern]$button.Pattern).Invoke()
    Write-Host 'Owned UIA form value and trusted fixture scroll action requested; server proof required.'
} catch {
    Write-Host "Long fixture UIA failed at $phase ($($_.Exception.GetType().FullName))."
    throw
}
