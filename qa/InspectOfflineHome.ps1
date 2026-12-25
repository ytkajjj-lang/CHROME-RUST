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
$name='Поиск в интернете'
$cond=[System.Windows.Automation.AndCondition]::new([System.Windows.Automation.Condition[]]@(
    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,$name),
    [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty,[System.Windows.Automation.ControlType]::Edit)
))
$deadline=(Get-Date).AddSeconds($TimeoutSeconds)
while ((Get-Date) -lt $deadline) {
    $hostElement=[System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$RootHandle)
    if (!$hostElement -or $hostElement.Current.ProcessId -ne $OwnerPid -or $hostElement.Current.ClassName -ne 'ChromeRustHostWindow') { throw 'Unexpected owned host.' }
    $found=$hostElement.FindAll([System.Windows.Automation.TreeScope]::Descendants,$cond)
    if ($found.Count -gt 1) { throw 'Ambiguous offline-home search control.' }
    if ($found.Count -eq 1) {
        $edit=$found[0]
        if ($edit.Current.ProcessId -ne $OwnerPid -or !$edit.Current.IsEnabled -or $edit.Current.IsOffscreen) { throw 'Offline-home renderer search control unavailable.' }
        Write-Host 'Actual accessible offline renderer document: PASS (local search control visible).'
        exit 0
    }
    Start-Sleep -Milliseconds 200
}
throw 'Offline home renderer accessibility not observed.'
