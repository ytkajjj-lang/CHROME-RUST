param(
    [Parameter(Mandatory=$true)][long]$RootHandle,
    [Parameter(Mandatory=$true)][uint32]$OwnerPid,
    [int]$TimeoutSeconds=15
)
# Read only the exact disposable browser's accessible renderer subtree. No
# browser account, internet request, global keyboard input or personal profile.
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Hosted Windows fixture only.' }
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
# Windows PowerShell 5.1 reads BOM-less scripts in the active ANSI code page.
# Keep source ASCII, but match the exact localized HTML aria-label.
$name=[System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('0J/QvtC40YHQuiDQsiDQuNC90YLQtdGA0L3QtdGC0LU='))
if ($TimeoutSeconds -lt 5 -or $TimeoutSeconds -gt 30) { throw 'Invalid UIA timeout.' }
Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs')
[ChromeRustQaWin32]::ValidateRoot([IntPtr]$RootHandle,$OwnerPid)
$nameCondition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,$name)
$editCondition=[System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Edit)
$conditions=[System.Windows.Automation.Condition[]]@($nameCondition,$editCondition)
$cond=[System.Windows.Automation.AndCondition]::new($conditions)
$deadline=(Get-Date).AddSeconds($TimeoutSeconds)
$last='No exact search name observed.'
Write-Host 'Probing exact owned offline renderer via UIA; no input or network.'
while ((Get-Date) -lt $deadline) {
    [ChromeRustQaWin32]::ValidateRoot([IntPtr]$RootHandle,$OwnerPid)
    try {
        $hostElement=[System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$RootHandle)
        if (!$hostElement -or $hostElement.Current.ProcessId -ne $OwnerPid -or
            $hostElement.Current.NativeWindowHandle -ne $RootHandle -or
            $hostElement.Current.ClassName -ne 'ChromeRustHostWindow') { throw 'Unexpected owned host.' }
        $found=$hostElement.FindAll([System.Windows.Automation.TreeScope]::Descendants,$cond)
        if ($found.Count -gt 1) { throw 'Ambiguous offline-home search control.' }
        if ($found.Count -eq 1) {
            $edit=$found[0]
            if ($edit.Current.ProcessId -ne $OwnerPid -or $edit.Current.Name -cne $name) { throw 'Unexpected offline-home search control ownership/name.' }
            if ($edit.Current.IsEnabled -and !$edit.Current.IsOffscreen) {
                Write-Host 'Actual accessible offline renderer document: PASS (local search control visible).'
                exit 0
            }
            $last="Exact owned search edit: enabled=$($edit.Current.IsEnabled), offscreen=$($edit.Current.IsOffscreen)"
        } else {
            $named=$hostElement.FindAll([System.Windows.Automation.TreeScope]::Descendants,$nameCondition)
            $last="Exact label matches=$($named.Count), exact Edit matches=0."
            if ($named.Count -eq 1 -and $named[0].Current.ProcessId -eq $OwnerPid) {
                $last += " Control type=$($named[0].Current.ControlType.ProgrammaticName)."
            }
        }
    } catch [System.Windows.Automation.ElementNotAvailableException] {
        # A renderer subtree may be replaced during its initial document commit.
        $last='UIA element unavailable during renderer commit.'
    }
    Start-Sleep -Milliseconds 200
}
throw "Offline home renderer accessibility not observed: $last"
