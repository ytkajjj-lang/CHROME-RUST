param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$ProfileDirectory,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [Parameter(Mandatory=$true)][string]$Exe,
    [int]$TimeoutSeconds = 45
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Native session restart requires Windows.' }
if ($TimeoutSeconds -lt 5 -or $TimeoutSeconds -gt 180) { throw 'Invalid timeout.' }
$base = [string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or $Manifest.start_url -ne ($base + '/one')) { throw 'Only the local fixture is allowed.' }
$qa = (Resolve-Path -LiteralPath $QaDirectory).Path
$expectedRoot = Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa)
if ((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[0-9a-f]{32}$' -or $qa -ne $expectedRoot) { throw 'Unexpected isolated QA directory.' }
foreach ($path in @($qa,$ProfileDirectory,$DownloadDirectory,$RequestLog)) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Reparse point in QA paths.' }
}
$profile = (Resolve-Path -LiteralPath $ProfileDirectory).Path
$downloads = (Resolve-Path -LiteralPath $DownloadDirectory).Path
$log = (Resolve-Path -LiteralPath $RequestLog).Path
if ($profile -ne (Join-Path $qa 'profile') -or $downloads -ne (Join-Path $qa 'downloads') -or $log -ne (Join-Path $qa 'requests.jsonl')) { throw 'Fixture paths escaped the isolated QA directory.' }
$exePath = (Resolve-Path -LiteralPath $Exe).Path
if ((Split-Path -Leaf $exePath) -ne 'chrome-rust.exe') { throw 'Select the verified bundle bootstrap.' }
$bundle = Split-Path -Parent $exePath
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
$steps = New-Object System.Collections.Generic.List[object]
$evidence = Join-Path $qa 'session-restart.json'
$step = 'setup'
$restart = $null

function Pass-Step([string]$Label) {
    $steps.Add([pscustomobject]@{ test=$Label; result='PASS' })
    Write-Host "Restart: PASS $Label"
}
function Completed([string]$Route, [int]$Status = 200) {
    $rows = @(Get-Content -LiteralPath $log -ErrorAction Stop | ForEach-Object {
        try { $_ | ConvertFrom-Json -ErrorAction Stop } catch {}
    })
    return @($rows | Where-Object { $_.route -eq $Route -and $_.method -eq 'GET' -and $_.status -eq $Status -and $_.completed -eq $true }).Count
}
function Wait-Until([System.Diagnostics.Process]$Process, [string]$Label, [scriptblock]$Predicate) {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    $last = ''
    while ((Get-Date) -lt $deadline) {
        $Process.Refresh()
        if ($Process.HasExited) { throw "Browser exited during $Label ($($Process.ExitCode))" }
        try { if (& $Predicate) { return } } catch { $last = $_.Exception.Message }
        Start-Sleep -Milliseconds 150
    }
    throw "Timeout waiting for $Label. $last"
}
function Read-Session([string]$ActiveUrl) {
    $state = Get-Content -LiteralPath (Join-Path $profile 'session.json') -Raw | ConvertFrom-Json
    $tabs = @($state.tabs)
    if ($state.version -ne 1 -or $tabs.Count -ne 2 -or $tabs[0].url -ne ($base + '/one') -or $tabs[1].url -ne ($base + '/two') -or $state.active -lt 0 -or $state.active -ge 2 -or $tabs[$state.active].url -ne $ActiveUrl) {
        throw 'Session tab order or active URL mismatch.'
    }
    if ($tabs[0].title -ne 'Fixture One' -or $tabs[1].title -ne 'Fixture Two') { throw 'Session titles missing.' }
    if (@($state.bookmarks).Count -ne 1 -or $state.bookmarks[0].url -ne ($base + '/two') -or $state.bookmarks[0].title -ne 'Fixture Two' -or $state.prefs.ad_block_enabled -ne $true -or @($state.prefs.ad_block_exceptions).Count -ne 1 -or $state.prefs.ad_block_exceptions[0] -ne '127.0.0.1') { throw 'Fixture bookmark or preferences did not persist.' }
}
function Close-TwoTabs([System.Diagnostics.Process]$Process, [IntPtr]$HostWindow) {
    $processOwner = [uint32]$Process.Id
    [ChromeRustQaWin32]::ValidateRoot($HostWindow,$processOwner)
    if (!$Process.CloseMainWindow()) { throw 'Browser refused normal window close.' }
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    $confirmed = $false
    while ((Get-Date) -lt $deadline -and !$confirmed) {
        $Process.Refresh()
        if ($Process.HasExited) { throw 'Browser exited before expected two-tab close confirmation.' }
        $confirmed = [ChromeRustQaWin32]::ConfirmOwnedExit($HostWindow,$processOwner)
        if (!$confirmed) { Start-Sleep -Milliseconds 100 }
    }
    if (!$confirmed) { throw 'Expected owned two-tab close confirmation not found.' }
    if (!$Process.WaitForExit($TimeoutSeconds * 1000)) { throw 'Browser did not exit after confirmed close.' }
    $Process.Refresh()
    if ($Process.ExitCode -ne 0) { throw "Browser exit code $($Process.ExitCode)." }
}
try {
    $step = 'prepare two fixture tabs and settings through native controls'
    $Browser.Refresh()
    $owner = [uint32]$Browser.Id
    $root = [IntPtr]$Browser.MainWindowHandle
    [ChromeRustQaWin32]::ValidateRoot($root,$owner)
    Wait-Until $Browser $step { [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 2 -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One') -eq 1 -and [ChromeRustQaWin32]::Address($root,$owner) -eq ($base + '/one') }
    [ChromeRustQaWin32]::ClickStatic($root,$owner,15)
    Wait-Until $Browser 'second tab' { [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 4 }
    $beforeTwo = Completed '/two'
    [ChromeRustQaWin32]::Navigate($root,$owner,($base + '/two'))
    Wait-Until $Browser 'two loaded' { (Completed '/two') -gt $beforeTwo -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture Two') -eq 1 -and [ChromeRustQaWin32]::Address($root,$owner) -eq ($base + '/two') }
    [ChromeRustQaWin32]::ClickStateControl($root,$owner,17)
    [ChromeRustQaWin32]::ToggleSettingsPanel($root,$owner)
    Wait-Until $Browser 'owned Settings' { [ChromeRustQaWin32]::SettingsPanelOpen($root,$owner) }
    [ChromeRustQaWin32]::OpenPrivacyCategory($root,$owner)
    Wait-Until $Browser 'relocated privacy filter controls' { [ChromeRustQaWin32]::PrivacyCategoryReady($root,$owner) -and [ChromeRustQaWin32]::RevealSettingsRow($root,$owner,20,$false) -and [ChromeRustQaWin32]::RevealSettingsRow($root,$owner,25,$true) }
    if ([ChromeRustQaWin32]::StateControlText($root,$owner,20) -ne 'Блокировка рекламы: выключена' -or [ChromeRustQaWin32]::StateControlText($root,$owner,25) -ne 'Исключение для текущего сайта: выключено') { throw 'Expected fresh disabled blocker and no exception.' }
    [ChromeRustQaWin32]::ClickStateControl($root,$owner,20)
    [ChromeRustQaWin32]::ClickStateControl($root,$owner,25)
    Wait-Until $Browser 'settings changed' { [ChromeRustQaWin32]::StateControlText($root,$owner,20) -eq 'Блокировка рекламы: включена' -and [ChromeRustQaWin32]::StateControlText($root,$owner,25) -eq 'Исключение для текущего сайта: включено' }
    [ChromeRustQaWin32]::ToggleSettingsPanel($root,$owner)
    Wait-Until $Browser 'Settings closed' { ![ChromeRustQaWin32]::SettingsPanelOpen($root,$owner) }
    Pass-Step $step

    $step = 'normal exit preserves active second tab and fixture bookmark/settings'
    Close-TwoTabs $Browser $root
    Read-Session ($base + '/two')
    Pass-Step $step

    $step = 'restart without start URL, same isolated profile, lazy first tab'
    $oneBefore = Completed '/one'
    $twoBefore = Completed '/two'
    $scriptBefore = Completed '/render-ready' 204
    # No --start-url: the application must restore the saved active second tab.
    $restart = Start-Process -FilePath $exePath -ArgumentList @('--profile-dir', ('"' + $profile + '"'), '--download-dir', ('"' + $downloads + '"')) -WorkingDirectory $bundle -PassThru
    $newOwner = [uint32]$restart.Id
    Wait-Until $restart 'restored active Two' {
        $newRoot = [IntPtr]$restart.MainWindowHandle
        if ($newRoot -eq [IntPtr]::Zero) { return $false }
        [ChromeRustQaWin32]::ValidateRoot($newRoot,$newOwner)
        (Completed '/two') -gt $twoBefore -and [ChromeRustQaWin32]::Address($newRoot,$newOwner) -eq ($base + '/two') -and [ChromeRustQaWin32]::TitleCount($newRoot,$newOwner,'Fixture One') -eq 1 -and [ChromeRustQaWin32]::TitleCount($newRoot,$newOwner,'Fixture Two') -eq 1 -and [ChromeRustQaWin32]::DynamicButtonCount($newRoot,$newOwner) -eq 4
    }
    $newRoot = [IntPtr]$restart.MainWindowHandle
    Start-Sleep -Seconds 2
    if ((Completed '/one') -ne $oneBefore -or (Completed '/render-ready' 204) -ne $scriptBefore) { throw 'Inactive restored tab loaded before it was selected.' }
    Pass-Step $step

    $step = 'restored preferences and bookmark visible in native controls'
    [ChromeRustQaWin32]::ToggleSettingsPanel($newRoot,$newOwner)
    Wait-Until $restart 'restored owned Settings' { [ChromeRustQaWin32]::SettingsPanelOpen($newRoot,$newOwner) }
    [ChromeRustQaWin32]::OpenPrivacyCategory($newRoot,$newOwner)
    Wait-Until $restart 'restored relocated privacy filter controls' { [ChromeRustQaWin32]::PrivacyCategoryReady($newRoot,$newOwner) -and [ChromeRustQaWin32]::RevealSettingsRow($newRoot,$newOwner,20,$false) -and [ChromeRustQaWin32]::RevealSettingsRow($newRoot,$newOwner,25,$true) }
    if ([ChromeRustQaWin32]::StateControlText($newRoot,$newOwner,20) -ne 'Блокировка рекламы: включена' -or [ChromeRustQaWin32]::StateControlText($newRoot,$newOwner,25) -ne 'Исключение для текущего сайта: включено') { throw 'Restored filter/exception caption mismatch.' }
    [ChromeRustQaWin32]::ToggleSettingsPanel($newRoot,$newOwner)
    Wait-Until $restart 'restored Settings closed' { ![ChromeRustQaWin32]::SettingsPanelOpen($newRoot,$newOwner) }
    [ChromeRustQaWin32]::ClickStateControl($newRoot,$newOwner,18)
    Wait-Until $restart 'bookmark panel populated' { [ChromeRustQaWin32]::TitleCount($newRoot,$newOwner,'Fixture Two') -eq 2 -and [ChromeRustQaWin32]::DynamicButtonCount($newRoot,$newOwner) -eq 5 }
    [ChromeRustQaWin32]::ClickStateControl($newRoot,$newOwner,18)
    Wait-Until $restart 'bookmark panel closed' { [ChromeRustQaWin32]::DynamicButtonCount($newRoot,$newOwner) -eq 4 }
    Pass-Step $step

    $step = 'select lazy first tab and execute fixture JavaScript'
    [ChromeRustQaWin32]::SelectTab($newRoot,$newOwner,'Fixture One')
    Wait-Until $restart 'first tab now loaded' { (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $scriptBefore -and [ChromeRustQaWin32]::Address($newRoot,$newOwner) -eq ($base + '/one') }
    Pass-Step $step

    $step = 'second normal exit preserves new active selection and original ordering'
    Close-TwoTabs $restart $newRoot
    Read-Session ($base + '/one')
    Pass-Step $step
    [pscustomobject]@{ status='PASS'; steps=$steps.ToArray(); note='All operations targeted only the fixture-owned browser/processes; no visual pixel verification.' } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $evidence -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{ test=$step; result='FAIL'; error=$_.Exception.Message })
    [pscustomobject]@{ status='FAIL'; steps=$steps.ToArray() } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $evidence -Encoding utf8
    throw
} finally {
    if ($restart) {
        $restart.Refresh()
        if (!$restart.HasExited) {
            [void]$restart.CloseMainWindow()
            if (!$restart.WaitForExit(10000)) { Stop-Process -Id $restart.Id -Force -ErrorAction SilentlyContinue }
        }
    }
}
