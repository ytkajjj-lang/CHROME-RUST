param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$ProfileDirectory,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [Parameter(Mandatory=$true)][string]$Exe,
    [int]$TimeoutSeconds=60
)
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT' -or $TimeoutSeconds -lt 10 -or $TimeoutSeconds -gt 90) { throw 'Native isolated history QA requires Windows and bounded timeout.' }
$base=[string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or $Manifest.start_url -ne ($base+'/one')) { throw 'Only the local fixture is allowed.' }
$qa=(Resolve-Path -LiteralPath $QaDirectory).Path
if ((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or $qa -ne (Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa))) { throw 'Unexpected isolated history root.' }
foreach ($path in @($qa,$ProfileDirectory,$DownloadDirectory,$RequestLog)) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Reparse point in QA paths.' }
}
$profile=(Resolve-Path -LiteralPath $ProfileDirectory).Path
$downloadRoot=(Resolve-Path -LiteralPath $DownloadDirectory).Path
$log=(Resolve-Path -LiteralPath $RequestLog).Path
if ($profile -ne (Join-Path $qa 'profile') -or $downloadRoot -ne (Join-Path $qa 'downloads') -or $log -ne (Join-Path $qa 'requests.jsonl')) { throw 'Fixture paths escaped isolated root.' }
$exePath=(Resolve-Path -LiteralPath $Exe).Path
if ((Split-Path -Leaf $exePath) -ne 'chrome-rust.exe') { throw 'Expected verified bundle bootstrap.' }
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
$historyPath=Join-Path $profile 'history.json'
$sessionPath=Join-Path $profile 'session.json'
$evidence=Join-Path $qa 'history-controls.json'
$steps=New-Object 'System.Collections.Generic.List[object]'
$step='setup'
$restart=$null
$owner=[uint32]$Browser.Id
$root=[IntPtr]$Browser.MainWindowHandle
[ChromeRustQaWin32]::ValidateRoot($root,$owner)
function Pass-Step([string]$Label) {
    $steps.Add([pscustomobject]@{test=$Label;result='PASS'})
    Write-Host "History: PASS $Label"
}
function Completed([string]$Route,[int]$Status=200) {
    return @(Get-Content -LiteralPath $log | ForEach-Object { try { $_|ConvertFrom-Json -ErrorAction Stop } catch {} } | Where-Object {
        $_.route -eq $Route -and $_.method -eq 'GET' -and $_.status -eq $Status -and $_.completed -eq $true
    }).Count
}
function Wait-Until([System.Diagnostics.Process]$Process,[string]$Label,[scriptblock]$Predicate) {
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $Process.Refresh()
        if ($Process.HasExited) { throw "Browser exited during $Label ($($Process.ExitCode))" }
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
function History-Is([bool]$Enabled,[string[]]$Urls) {
    if (!(Test-Path -LiteralPath $historyPath -PathType Leaf)) { return $false }
    if ((Get-Item -LiteralPath $historyPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'History file is a reparse point.' }
    try { $h=Get-Content -LiteralPath $historyPath -Raw -ErrorAction Stop|ConvertFrom-Json -ErrorAction Stop }
    catch { return $false }
    if ($h.version -ne 1 -or $h.enabled -isnot [bool] -or $h.enabled -ne $Enabled -or @($h.entries).Count -ne $Urls.Count) { return $false }
    foreach ($entry in @($h.entries)) {
        if ($entry.url -notin $Urls -or $entry.url.Contains('?') -or $entry.url.Contains('#') -or
            $entry.title -ne '' -or $entry.visited_unix -le 0) { return $false }
    }
    return @(Compare-Object @($h.entries.url|Sort-Object) @($Urls|Sort-Object)).Count -eq 0
}
function Ensure-Panel([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue,[bool]$Open) {
    if ([ChromeRustQaWin32]::HistoryPanelOpen($Window,$PidValue) -ne $Open) {
        [ChromeRustQaWin32]::ToggleHistoryPanel($Window,$PidValue)
    }
    Wait-Until $Process 'owned history panel state' { [ChromeRustQaWin32]::HistoryPanelOpen($Window,$PidValue) -eq $Open }
}
function Action([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue,[string]$Kind) {
    Ensure-Panel $Process $Window $PidValue $true
    [ChromeRustQaWin32]::PostHistoryAction($Window,$PidValue,$Kind)
    Wait-Until $Process "exact owned history $Kind confirmation" { [ChromeRustQaWin32]::ConfirmOwnedHistory($Window,$PidValue,$Kind) }
}
function Navigate-One([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue,[string]$Url) {
    $oneBefore=Completed '/one'
    $jsBefore=Completed '/render-ready' 204
    [ChromeRustQaWin32]::Navigate($Window,$PidValue,$Url)
    Wait-Until $Process 'fresh One HTTP/renderer callback and committed session' {
        (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $jsBefore -and
        [ChromeRustQaWin32]::Address($Window,$PidValue) -eq $Url -and (Session-Is $Url)
    }
}
function Close-One([System.Diagnostics.Process]$Process) {
    if (!$Process.CloseMainWindow() -or !$Process.WaitForExit($TimeoutSeconds*1000)) { throw 'History fixture browser refused normal exit.' }
    $Process.Refresh()
    if ($Process.ExitCode -ne 0) { throw "History fixture exit code $($Process.ExitCode)." }
}
try {
    $step='default history off and no file after committed navigation'
    if (Test-Path -LiteralPath $historyPath) { throw 'Fresh history profile unexpectedly has a history file.' }
    Navigate-One $Browser $root $owner ($base+'/one?disabled=synthetic-fixture#local')
    Ensure-Panel $Browser $root $owner $true
    if ([ChromeRustQaWin32]::HistoryRecordingText($root,$owner) -ne 'Запись истории выключена' -or (Test-Path -LiteralPath $historyPath)) { throw 'History recorded before opt-in.' }
    Pass-Step $step

    $step='explicit opt-in via exact native confirmation'
    Action $Browser $root $owner 'enable'
    Wait-Until $Browser $step { (History-Is $true @()) -and [ChromeRustQaWin32]::HistoryRecordingText($root,$owner) -eq 'Запись истории включена' }
    Pass-Step $step

    $step='successful main-frame visit stored only redacted URL'
    Navigate-One $Browser $root $owner ($base+'/one?optin=synthetic-fixture#local-anchor')
    Wait-Until $Browser $step { History-Is $true @($base+'/one') }
    Pass-Step $step

    $step='404 main frame excluded; subsequent successful visit recorded'
    $errorBefore=Completed '/history-error' 404
    $markerBefore=Completed '/history-error-ready' 204
    [ChromeRustQaWin32]::Navigate($root,$owner,($base+'/history-error?inert=fixture#local'))
    Wait-Until $Browser 'local main-frame 404 and renderer proof' { (Completed '/history-error' 404) -gt $errorBefore -and (Completed '/history-error-ready' 204) -gt $markerBefore }
    $twoBefore=Completed '/two'
    $twoUrl=$base+'/two?optin=synthetic-fixture#local-anchor'
    [ChromeRustQaWin32]::Navigate($root,$owner,$twoUrl)
    Wait-Until $Browser 'successful next page and redacted history' { (Completed '/two') -gt $twoBefore -and (Session-Is $twoUrl) -and (History-Is $true @(($base+'/one'),($base+'/two'))) }
    Pass-Step $step

    $step='reopen sanitized fixture history row using owned native button'
    Ensure-Panel $Browser $root $owner $true
    $oneBefore=Completed '/one'
    $jsBefore=Completed '/render-ready' 204
    [ChromeRustQaWin32]::OpenFixtureHistoryRow($root,$owner,($base+'/one'))
    Wait-Until $Browser $step { (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $jsBefore -and (Session-Is ($base+'/one')) -and (History-Is $true @(($base+'/one'),($base+'/two'))) }
    Pass-Step $step

    $step='explicit clear leaves recording enabled and current session intact'
    Action $Browser $root $owner 'clear'
    Wait-Until $Browser $step { (History-Is $true @()) -and (Session-Is ($base+'/one')) }
    Pass-Step $step

    $step='disable clears new entry and writes disabled empty tombstone'
    Navigate-One $Browser $root $owner ($base+'/one?second=fixture#local')
    Wait-Until $Browser 'recorded entry before disable' { History-Is $true @($base+'/one') }
    # Deny replacement, not reading, of this single verified disposable file.
    # This is a real NTFS sharing failure, NOT a timing/slow-drive measurement.
    # No time-based worker hooks, production flags, user files, or ACL changes.
    $held=$null
    try {
        $held=[IO.File]::Open($historyPath,[IO.FileMode]::Open,[IO.FileAccess]::Read,[IO.FileShare]::Read)
        Action $Browser $root $owner 'disable'
        Wait-Until $Browser 'explicit disk failure visible without a blocking error window' {
            ([ChromeRustQaWin32]::SecurityStatus($root,$owner)).StartsWith('Не удалось сохранить профиль:')
        }
        if (!(History-Is $true @($base+'/one')) -or [ChromeRustQaWin32]::HistoryRecordingText($root,$owner) -ne 'Запись истории выключена') { throw 'Disk error did not preserve the previous checkpoint and live recording-off state.' }
        $url=$base+'/one?during=write-failure#local'
        $oneBefore=Completed '/one'; $jsBefore=Completed '/render-ready' 204
        [ChromeRustQaWin32]::Navigate($root,$owner,$url)
        Wait-Until $Browser 'new loopback HTTP and renderer callback while profile replacement is denied' {
            (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $jsBefore -and [ChromeRustQaWin32]::Address($root,$owner) -eq $url
        }
        if (!(History-Is $true @($base+'/one')) -or (Session-Is $url)) { throw 'Uncommitted profile was reported on disk while writes were denied.' }
    } finally { if ($held) { $held.Dispose() } }
    Wait-Until $Browser 'retry persists the latest navigation, history tombstone and matching acknowledgement' {
        (History-Is $false @()) -and (Session-Is $url) -and [ChromeRustQaWin32]::SecurityStatus($root,$owner) -eq 'Локальная история отключена и очищена.'
    }
    Pass-Step 'owned profile: failed disable retained last disk checkpoint; CEF navigation continued; autosave retried and acknowledged after release'
    Navigate-One $Browser $root $owner ($base+'/one')
    if (!(History-Is $false @())) { throw 'Disabled tombstone changed after navigation.' }
    Close-One $Browser
    if (!(History-Is $false @()) -or !(Session-Is ($base+'/one'))) { throw 'Normal exit changed disabled state or session.' }
    Pass-Step $step

    $step='normal restart keeps history off; fresh visits still excluded'
    $oneBefore=Completed '/one';$jsBefore=Completed '/render-ready' 204
    $restart=Start-Process -FilePath $exePath -ArgumentList @('--profile-dir',('"' + $profile + '"'),'--download-dir',('"' + $downloadRoot + '"')) -WorkingDirectory (Split-Path -Parent $exePath) -PassThru
    $newOwner=[uint32]$restart.Id
    Wait-Until $restart 'restored active fixture' {
        $newWindow=[IntPtr]$restart.MainWindowHandle
        if ($newWindow -eq [IntPtr]::Zero) { return $false }
        [ChromeRustQaWin32]::ValidateRoot($newWindow,$newOwner)
        (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $jsBefore -and (Session-Is ($base+'/one')) -and (History-Is $false @())
    }
    $newRoot=[IntPtr]$restart.MainWindowHandle
    Ensure-Panel $restart $newRoot $newOwner $true
    if ([ChromeRustQaWin32]::HistoryRecordingText($newRoot,$newOwner) -ne 'Запись истории выключена') { throw 'Recording was not restored disabled.' }
    Navigate-One $restart $newRoot $newOwner ($base+'/one?restart=synthetic-fixture#local')
    Navigate-One $restart $newRoot $newOwner ($base+'/one')
    Close-One $restart
    if (!(History-Is $false @()) -or !(Session-Is ($base+'/one'))) { throw 'Restart/exit changed disabled tombstone or session.' }
    Pass-Step $step
    [pscustomobject]@{status='PASS';steps=$steps.ToArray();note='Fresh isolated loopback profile; no personal history or global input. History redaction does not imply cookies/cache/session are erased.'}|ConvertTo-Json -Depth 5|Set-Content -LiteralPath $evidence -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{test=$step;result='FAIL';error=$_.Exception.Message})
    [pscustomobject]@{status='FAIL';steps=$steps.ToArray()}|ConvertTo-Json -Depth 5|Set-Content -LiteralPath $evidence -Encoding utf8
    throw
} finally {
    if ($restart) {
        $restart.Refresh()
        if (!$restart.HasExited) {
            [void]$restart.CloseMainWindow()
            if (!$restart.WaitForExit(10000)) { Stop-Process -Id $restart.Id -Force -ErrorAction SilentlyContinue }
        }
        $restart.Dispose()
    }
}
