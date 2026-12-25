param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$ProfileDirectory,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [int]$TimeoutSeconds=45
)
$ErrorActionPreference='Stop'
# Harmless fixture only, hosted Windows CI, no user's normal profile or OS handlers.
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or
    $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $TimeoutSeconds -lt 15 -or $TimeoutSeconds -gt 90) {
    throw 'Security QA requires disposable hosted Windows CI and bounded timeout.'
}
$base=[string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or $Manifest.start_url -ne ($base+'/one')) { throw 'Only the local fixture is allowed.' }
$qa=(Resolve-Path -LiteralPath $QaDirectory).Path
if ((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or
    $qa -ne (Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa))) { throw 'Unexpected isolated security root.' }
foreach ($path in @($qa,$ProfileDirectory,$DownloadDirectory,$RequestLog)) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Reparse point in QA paths.' }
}
$profile=(Resolve-Path -LiteralPath $ProfileDirectory).Path
$downloadRoot=(Resolve-Path -LiteralPath $DownloadDirectory).Path
$log=(Resolve-Path -LiteralPath $RequestLog).Path
if ($profile -ne (Join-Path $qa 'profile') -or $downloadRoot -ne (Join-Path $qa 'downloads') -or $log -ne (Join-Path $qa 'requests.jsonl')) { throw 'Fixture paths escaped isolated root.' }
$missing=Join-Path $qa 'never-created-security-marker.txt'
$proof=$Manifest.security_proof
if (!$proof -or $proof.page_url -ne ($base+'/security-proof') -or
    $proof.marker_uri -ne 'chromerust-marker:ignored' -or $proof.event_route -ne '/security-proof-event') { throw 'Unexpected inert security fixture.' }
$localUri=[Uri][string]$proof.file_uri
if (!$localUri.IsFile -or $localUri.IsUnc -or $localUri.Host -or
    [IO.Path]::GetFullPath($localUri.LocalPath) -ne $missing -or (Test-Path -LiteralPath $missing)) {
    throw 'Expected only the nonexistent local QA marker file.'
}
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
$sessionPath=Join-Path $profile 'session.json'
$evidence=Join-Path $qa 'security-controls.json'
$steps=New-Object 'System.Collections.Generic.List[object]'
$step='setup'
$Browser.Refresh()
$owner=[uint32]$Browser.Id
$ownerStarted=$Browser.StartTime.ToUniversalTime()
$root=[IntPtr]$Browser.MainWindowHandle
[ChromeRustQaWin32]::ValidateRoot($root,$owner)
$pageId=$null
$windowBaseline=0
$buttonBaseline=0
function Pass-Step([string]$Label,[object]$Details=$null) {
    $steps.Add([pscustomobject]@{test=$Label;result='PASS';details=$Details})
    Write-Host "Security: PASS $Label"
}
function Get-Rows {
    if (!(Test-Path -LiteralPath $log)) { return @() }
    try { return @(Get-Content -LiteralPath $log -ErrorAction Stop | ForEach-Object {
        try { $_|ConvertFrom-Json -ErrorAction Stop } catch {}
    }) } catch { return @() }
}
function Completed([string]$Route,[int]$Status=200) {
    return @(Get-Rows|Where-Object {$_.route -eq $Route -and $_.method -eq 'GET' -and $_.status -eq $Status -and $_.completed -eq $true}).Count
}
function Wait-Until([string]$Label,[scriptblock]$Predicate) {
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $Browser.Refresh()
        if ($Browser.HasExited -or $Browser.StartTime.ToUniversalTime() -ne $ownerStarted) { throw "Owned browser changed during $Label" }
        [ChromeRustQaWin32]::ValidateRoot($root,$owner)
        if (& $Predicate) { return }
        Start-Sleep -Milliseconds 150
    }
    throw "Timeout waiting for $Label"
}
function Session-Is([string]$Url) {
    try {
        $s=Get-Content -LiteralPath $sessionPath -Raw -ErrorAction Stop|ConvertFrom-Json -ErrorAction Stop
        return $s.version -eq 1 -and @($s.tabs).Count -eq 1 -and $s.active -eq 0 -and $s.tabs[0].url -eq $Url
    } catch { return $false }
}
function Event-Count([string]$Kind,[string]$Stage) {
    $events=@(Get-Rows|Where-Object {$_.route -eq '/security-proof-event' -and $_.page_id})
    $pages=@($events|Select-Object -ExpandProperty page_id -Unique)
    if ($pages.Count -ne 1 -or $pages[0] -ne $pageId) { throw 'Original local fixture document changed or disappeared.' }
    $selected=@($events|Where-Object {$_.kind -eq $Kind -and $_.stage -eq $Stage})
    if (@($selected|Where-Object {!$_.trusted -or !$_.activated}).Count -gt 0) { throw 'Inert test action lacked native trusted activation.' }
    return $selected.Count
}
function Invoke-OwnedFixture([ValidateSet('marker','file','popup','verify','blob','permission')][string]$Kind) {
    $winPS=Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
    $helper=Join-Path $PSScriptRoot 'InvokeSecurityMarker.ps1'
    # $qa is the already validated, fresh non-reparse local QA root. Verify may
    # run twice: unique log names keep both child observations.
    $suffix=$Kind+'-'+[guid]::NewGuid().ToString('N')
    $stdout=Join-Path $qa ('security-uia-'+$suffix+'.stdout.log')
    $stderr=Join-Path $qa ('security-uia-'+$suffix+'.stderr.log')
    if ((Test-Path -LiteralPath $stdout) -or (Test-Path -LiteralPath $stderr)) { throw 'Unexpected existing security UIA evidence logs.' }
    $proc=Start-Process -FilePath $winPS -ArgumentList @('-NoProfile','-NonInteractive','-STA','-File',('"' + $helper + '"'),'-RootHandle',([string]$root.ToInt64()),'-OwnerPid',([string]$owner),'-Action',$Kind) -NoNewWindow -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
    try {
        if (!$proc.WaitForExit(25000)) {
            Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
            $null=$proc.WaitForExit(3000)
            throw 'Owned inert UIA helper timed out.'
        }
        if ($proc.ExitCode -ne 0) { throw "Owned inert UIA failed ($($proc.ExitCode))." }
    } finally {
        foreach ($path in @($stdout,$stderr)) {
            if (Test-Path -LiteralPath $path -PathType Leaf) {
                Write-Host "Security UIA $([IO.Path]::GetFileName($path)):"
                Get-Content -LiteralPath $path -TotalCount 40 | ForEach-Object { Write-Host $_.Substring(0,[Math]::Min(1024,$_.Length)) }
            }
        }
        $proc.Dispose()
    }
}
function Assert-LocalState([bool]$CheckAddress=$true) {
    if ($CheckAddress -and [ChromeRustQaWin32]::Address($root,$owner) -ne [string]$proof.page_url) {
        throw 'Current native address unexpectedly left the local fixture.'
    }
    if ([ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -ne $buttonBaseline -or
        [ChromeRustQaWin32]::OwnedVisibleTopLevelCount($root,$owner) -ne $windowBaseline) {
        throw 'Unexpected owned tab or visible top-level window.'
    }
    if (!(Session-Is $proof.page_url) -or (Test-Path -LiteralPath $missing) -or
        @(Get-ChildItem -LiteralPath $downloadRoot -Force).Count -ne 0) {
        throw 'Committed local session, nonexistent marker or empty downloads state changed.'
    }
}
function Test-PageAction([string]$Kind) {
    $beforeAttempt=Event-Count $Kind 'attempt'
    $beforeAfter=Event-Count $Kind 'after'
    Invoke-OwnedFixture $Kind
    Wait-Until "trusted inert $Kind attempt and same-document receipt" {
        (Event-Count $Kind 'attempt') -gt $beforeAttempt -and (Event-Count $Kind 'after') -gt $beforeAfter
    }
    if ((Event-Count $Kind 'attempt') -ne $beforeAttempt+1 -or (Event-Count $Kind 'after') -ne $beforeAfter+1) {
        throw 'Inert action was duplicated.'
    }
    Assert-LocalState
}
try {
    $step='load ordinary local security fixture and establish committed renderer state'
    [ChromeRustQaWin32]::Navigate($root,$owner,$proof.page_url)
    Wait-Until $step {
        (Completed '/security-proof') -gt 0 -and (Session-Is $proof.page_url) -and
        [ChromeRustQaWin32]::Address($root,$owner) -eq [string]$proof.page_url -and
        @(Get-Rows|Where-Object {$_.route -eq '/security-proof-event' -and $_.kind -eq 'ready' -and $_.stage -eq 'ready' -and $_.page_id}).Count -eq 1
    }
    $pageId=@(Get-Rows|Where-Object {$_.route -eq '/security-proof-event' -and $_.kind -eq 'ready' -and $_.stage -eq 'ready'})[0].page_id
    $buttonBaseline=[ChromeRustQaWin32]::DynamicButtonCount($root,$owner)
    $windowBaseline=[ChromeRustQaWin32]::OwnedVisibleTopLevelCount($root,$owner)
    if ($buttonBaseline -lt 1 -or $windowBaseline -ne 1) { throw 'Unexpected fixture native baseline.' }
    Assert-LocalState
    Pass-Step $step @{owned_visible_windows=$windowBaseline;owned_dynamic_buttons=$buttonBaseline}

    foreach ($kind in @('marker','file','popup')) {
        $step="trusted web $kind inert action remains on original local page"
        Test-PageAction $kind
        Pass-Step $step @{original_renderer_receipt=$true;committed_http_unchanged=$true;owned_window_and_tab_counts_unchanged=$true}
    }

    $step='trusted local Notification permission is explicitly denied without notification or new native window'
    $beforeAttempt=Event-Count 'permission' 'attempt'
    $beforeDenied=Event-Count 'permission' 'denied'
    $beforeOther=Event-Count 'permission' 'not-denied'
    Invoke-OwnedFixture 'permission'
    Wait-Until $step {
        if ((Event-Count 'permission' 'not-denied') -gt $beforeOther) { throw 'Local permission request was not explicitly denied.' }
        (Event-Count 'permission' 'attempt') -eq $beforeAttempt+1 -and (Event-Count 'permission' 'denied') -eq $beforeDenied+1
    }
    Assert-LocalState
    Pass-Step $step @{browser_permission='denied';original_renderer_receipt=$true;owned_window_and_tab_counts_unchanged=$true;no_notification_or_device_requested=$true}

    foreach ($kind in @('marker','file')) {
        $step="native address $kind rejected with explicit policy status"
        $expected=if ($kind -eq 'marker') {
            'Схема «chromerust-marker» не поддерживается Chrome-Rust. Адрес не передан в системную оболочку.'
        } else {
            'Локальные и сетевые файловые пути заблокированы.'
        }
        [ChromeRustQaWin32]::AttemptDeniedFixtureAddress($root,$owner,$kind,$qa)
        Wait-Until $step { [ChromeRustQaWin32]::SecurityStatus($root,$owner) -eq $expected -and [ChromeRustQaWin32]::StatusVisible($root,$owner) }
        # The edit may retain the rejected typed input, but the committed
        # document and native tab must remain the same. A trusted local button
        # emits a fresh receipt from the original renderer after the rejection.
        $before=Event-Count 'verify' 'after'
        Invoke-OwnedFixture 'verify'
        Wait-Until 'original renderer still active after address rejection' {(Event-Count 'verify' 'after') -gt $before}
        Assert-LocalState $false
        Wait-Until 'meaningful rejection toast expires without clearing owned base text' { ![ChromeRustQaWin32]::StatusVisible($root,$owner) -and [ChromeRustQaWin32]::SecurityStatus($root,$owner) -eq $expected }
        Pass-Step $step @{explicit_rejection=$true;rejection_toast_visible=$true;toast_expired=$true;original_renderer_receipt=$true;committed_http_unchanged=$true}
    }

    $step='neutral renderer blob clears old site address and is not restored'
    $before=Event-Count 'blob' 'attempt'
    Invoke-OwnedFixture 'blob'
    Wait-Until $step {
        (Event-Count 'blob' 'attempt') -gt $before -and
        [ChromeRustQaWin32]::Address($root,$owner) -eq 'blob: [временная страница]' -and
        (Session-Is 'about:blank') -and
        [ChromeRustQaWin32]::OwnedVisibleTopLevelCount($root,$owner) -eq $windowBaseline -and
        [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq $buttonBaseline
    }
    Pass-Step $step @{display_identity_neutral=$true;session_blank=$true;no_os_launch=$true}

    $step='normal loopback navigation still works after all inert rejections'
    $oneBefore=Completed '/one';$readyBefore=Completed '/render-ready' 204
    [ChromeRustQaWin32]::Navigate($root,$owner,($base+'/one'))
    Wait-Until $step {
        (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $readyBefore -and
        (Session-Is ($base+'/one')) -and [ChromeRustQaWin32]::Address($root,$owner) -eq ($base+'/one') -and
        [ChromeRustQaWin32]::OwnedVisibleTopLevelCount($root,$owner) -eq $windowBaseline -and
        [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq $buttonBaseline
    }
    if ((Test-Path -LiteralPath $missing) -or @(Get-ChildItem -LiteralPath $downloadRoot -Force).Count -ne 0) { throw 'Unexpected fixture data creation.' }
    Pass-Step $step
    [pscustomobject]@{status='PASS';steps=$steps.ToArray();limitation='Only an unregistered inert marker, nonexistent owned local file and ordinary local Notification permission request (no notification, location or device access). No OS handlers, real programs, shell invocation or remote file path. Original renderer and committed page and owned tab/window state were verified, not a universal malware/exploit guarantee.'}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $evidence -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{test=$step;result='FAIL';error=$_.Exception.Message})
    [pscustomobject]@{status='FAIL';steps=$steps.ToArray()}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $evidence -Encoding utf8
    throw
}
