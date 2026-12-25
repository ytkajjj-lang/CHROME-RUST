param(
    [Parameter(Mandatory=$true)][long]$RootHandle,
    [Parameter(Mandatory=$true)][uint32]$OwnerPid,
    [ValidateSet('marker','file','popup','verify','blob','permission')][string]$Action,
    [int]$TimeoutSeconds = 12
)
# Windows PowerShell STA / UIAutomationClient: invoke exactly one inert accessible
# fixture button owned by the known browser host, no global input or DOM script.
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'Hosted Windows security fixture UIA only.' }
$name = switch ($Action) { 'marker' {'Test inert marker'} 'file' {'Test nonexistent file'} 'popup' {'Test inert popup'} 'verify' {'Verify fixture still open'} 'blob' {'Open neutral opaque document'} 'permission' {'Test local permission denial'} }
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$RootHandle)
if (!$root -or $root.Current.ProcessId -ne $OwnerPid -or
    $root.Current.NativeWindowHandle -ne $RootHandle -or
    $root.Current.ClassName -ne 'ChromeRustHostWindow') { throw 'Unexpected UIA host ownership/class.' }
$conditions = [System.Windows.Automation.Condition[]]@(
    [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $name),
    [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
)
$condition = [System.Windows.Automation.AndCondition]::new($conditions)
$deadline = (Get-Date).AddSeconds($TimeoutSeconds)
while ((Get-Date) -lt $deadline) {
    $hostElement = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$RootHandle)
    if (!$hostElement -or $hostElement.Current.ProcessId -ne $OwnerPid -or
        $hostElement.Current.ClassName -ne 'ChromeRustHostWindow') { throw 'Host changed during UIA.' }
    $buttons = $hostElement.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
    if ($buttons.Count -gt 1) { throw 'Security fixture button is ambiguous.' }
    if ($buttons.Count -eq 1) {
        $element = $buttons[0]
        if ($element.Current.ProcessId -ne $OwnerPid -or $element.Current.IsOffscreen -or
            !$element.Current.IsEnabled -or $element.Current.Name -ne $name) {
            throw 'Unexpected or offscreen security fixture button.'
        }
        $pattern = $null
        if (!$element.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
            throw 'Security fixture button has no accessible InvokePattern.'
        }
        ([System.Windows.Automation.InvokePattern]$pattern).Invoke()
        Write-Host 'Invoked exact owned inert fixture button via native UI Automation.'
        exit 0
    }
    Start-Sleep -Milliseconds 200
}
throw 'Owned inert fixture button was not exposed to UI Automation; no simulated fallback attempted.'
