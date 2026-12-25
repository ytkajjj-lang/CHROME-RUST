param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [int]$TimeoutSeconds = 45
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Extended native smoke requires Windows.' }
if ($TimeoutSeconds -lt 5 -or $TimeoutSeconds -gt 180) { throw 'Invalid timeout.' }
$base = [string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$') { throw 'Only the isolated local fixture is allowed.' }
Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs')
$Browser.Refresh()
if ($Browser.HasExited -or $Browser.MainWindowHandle -eq 0) { throw 'No browser host window.' }
$owner = [uint32]$Browser.Id
$root = [IntPtr]$Browser.MainWindowHandle
[ChromeRustQaWin32]::ValidateRoot($root, $owner)
$steps = New-Object System.Collections.Generic.List[object]
$resultFile = Join-Path $QaDirectory 'extended-controls.json'
$step = 'setup'
$terminalCaption=''
function Pass-Step([string]$Name, $Details=$null) {
    $record=[ordered]@{test=$Name;result='PASS'}
    if($null -ne $Details){$record.evidence=$Details}
    $steps.Add([pscustomobject]$record)
    Write-Host "Extended: PASS $Name"
}
function Wait-Until([string]$Label, [scriptblock]$Predicate) {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    $last = ''
    while ((Get-Date) -lt $deadline) {
        $Browser.Refresh()
        if ($Browser.HasExited) { throw "Browser unexpectedly exited during $Label" }
        try {
            if (& $Predicate) { return }
        } catch { $last = $_.Exception.Message }
        Start-Sleep -Milliseconds 150
    }
    throw "Timeout waiting for $Label. $last"
}
function Completed([string]$Route) {
    if (!(Test-Path -LiteralPath $RequestLog)) { return 0 }
    try {
        $rows = @(Get-Content -LiteralPath $RequestLog -ErrorAction Stop | ForEach-Object {
            try { $_ | ConvertFrom-Json -ErrorAction Stop } catch {}
        })
        return @($rows | Where-Object { $_.route -eq $Route -and $_.method -eq 'GET' -and $_.status -eq 200 -and $_.completed -eq $true }).Count
    } catch { return 0 }
}
function Address-Is([string]$Url) {
    return [ChromeRustQaWin32]::Address($root,$owner) -eq $Url
}
function Find-VerifiedDownload {
    $definition = $Manifest.downloads.PSObject.Properties['/download'].Value
    if (!$definition -or $definition.filename -ne 'fixture-1m.bin' -or
        $definition.bytes -ne 1048576 -or $definition.sha256 -notmatch '^[0-9a-f]{64}$') {
        throw 'Unexpected local fixture download manifest.'
    }
    # Source downloads.rs reserves a PID-owned nested directory; never search elsewhere.
    $folders = @(Get-ChildItem -LiteralPath $DownloadDirectory -Directory | Where-Object {
        $_.Name -match ('^chrome-' + [regex]::Escape([string]$owner) + '-[0-9]+-[0-9]+$') -and
            -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
    })
    $files = @($folders | ForEach-Object {
        $path = Join-Path $_.FullName $definition.filename
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            $f = Get-Item -LiteralPath $path
            if (-not ($f.Attributes -band [IO.FileAttributes]::ReparsePoint)) { $f }
        }
    })
    if ($files.Count -gt 1) { throw 'Ambiguous fixture download files.' }
    if ($files.Count -ne 1 -or $files[0].Length -ne $definition.bytes) { return $false }
    try { return (Get-FileHash -LiteralPath $files[0].FullName -Algorithm SHA256).Hash -eq $definition.sha256 }
    catch { return $false }
}
# Best-effort exact fixture-only failure observations. Do not retry closing,
# change navigation, open another panel, read arbitrary captions or dismiss a
# dialog after failure. The original error always remains the failing result.
function Failure-Snapshot {
    $report=[ordered]@{terminal_caption_seen=$terminalCaption;download_http_completed=(Completed '/download')}
    try{$report.file_sha_verified=[bool](Find-VerifiedDownload)}catch{$report.file_sha_verified='UNAVAILABLE'}
    try{
        $Browser.Refresh()
        if($Browser.HasExited){$report.browser_exited=$true;return [pscustomobject]$report}
        [ChromeRustQaWin32]::ValidateRoot($root,$owner)
        $address=[ChromeRustQaWin32]::Address($root,$owner)
        $report.address=if($address -cin @('',($base+'/one'),($base+'/two'),($base+'/download'))){$address}else{'UNEXPECTED_REDACTED'}
        $report.title_one=[ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One')
        $report.title_two=[ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture Two')
        $report.dynamic_buttons=[ChromeRustQaWin32]::DynamicButtonCount($root,$owner)
        $report.panel=[ChromeRustQaWin32]::DownloadsPanelState($root,$owner)
        $report.status_visible=[ChromeRustQaWin32]::StatusVisible($root,$owner)
        $status=[ChromeRustQaWin32]::SecurityStatus($root,$owner)
        $safe=@('Готово','Готово.','Загрузка…','Переход завершён или отменён.','Загрузка завершена','В этой вкладке незавершённая загрузка. Завершите или отмените её в Ctrl+J.','Началась загрузка. Закрытие вкладки отменено.')
        $report.status=if($status -cin $safe){$status}else{'OTHER_REDACTED'}
        if($report.panel -eq 'DOWNLOADS'){
            $report.visible_fixture_rows=@(foreach($state in @('Загружается','Пауза','Прервана','Готово','Отменена','Ошибка загрузки')){
                $caption=[ChromeRustQaWin32]::DownloadCaption($root,$owner,'fixture-1m.bin',$state)
                if($caption){$caption}
            })
        }else{$report.visible_fixture_rows=@()}
    }catch{$report.native_observation='UNAVAILABLE'}
    return [pscustomobject]$report
}
try {
    $step = 'first tab'
    Wait-Until $step { (Address-Is ($base + '/one')) -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One') -eq 1 }
    if ((Completed '/one') -lt 1) { throw 'First fixture response missing.' }
    if ([ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -ne 2) { throw 'Expected a fresh isolated one-tab profile.' }
    Pass-Step $step

    $step = 'new tab native button'
    [ChromeRustQaWin32]::ClickStatic($root,$owner,15)
    Wait-Until $step { [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 4 }
    Pass-Step $step

    $step = 'native new tab renders local offline start page'
    Wait-Until $step { (Address-Is '') -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Новая вкладка') -eq 1 }
    if ($env:GITHUB_ACTIONS -eq 'true' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted') {
        $winPS=Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
        $helper=Join-Path $PSScriptRoot 'InspectOfflineHome.ps1'
        $qa=(Resolve-Path -LiteralPath $QaDirectory).Path
        if ((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or
            $qa -ne (Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa)) -or
            ((Get-Item -LiteralPath $qa -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Unexpected offline-home QA log root.' }
        $stdout=Join-Path $qa 'offline-home-uia.stdout.log'
        $stderr=Join-Path $qa 'offline-home-uia.stderr.log'
        if ((Test-Path -LiteralPath $stdout) -or (Test-Path -LiteralPath $stderr)) { throw 'Unexpected existing offline-home evidence logs.' }
        $inspect=Start-Process -FilePath $winPS -ArgumentList @('-NoProfile','-NonInteractive','-STA','-File',('"' + $helper + '"'),'-RootHandle',([string]$root.ToInt64()),'-OwnerPid',([string]$owner)) -NoNewWindow -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
        try {
            if (!$inspect.WaitForExit(30000)) {
                Stop-Process -Id $inspect.Id -Force -ErrorAction SilentlyContinue
                $null=$inspect.WaitForExit(3000)
                throw 'Owned offline-home UIA timed out.'
            }
            if ($inspect.ExitCode -ne 0) { throw "Offline-home renderer control not observed (child exit $($inspect.ExitCode))." }
        } finally {
            foreach ($path in @($stdout,$stderr)) {
                if (Test-Path -LiteralPath $path -PathType Leaf) {
                    Write-Host "Offline-home $([IO.Path]::GetFileName($path)):"
                    Get-Content -LiteralPath $path -TotalCount 40 | ForEach-Object { Write-Host $_.Substring(0,[Math]::Min(1024,$_.Length)) }
                }
            }
            $inspect.Dispose()
        }
        Pass-Step $step
    } else {
        Write-Host 'Offline renderer UIA check not attempted outside hosted QA (native blank tab title/address verified).';
    }

    $step = 'second tab address navigation to Two'
    $beforeTwo = Completed '/two'
    [ChromeRustQaWin32]::Navigate($root,$owner,($base + '/two'))
    Wait-Until $step { (Completed '/two') -gt $beforeTwo -and (Address-Is ($base + '/two')) -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture Two') -eq 1 }
    Pass-Step $step

    $step = 'switch first tab retains URL'
    [ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture One')
    Wait-Until $step { Address-Is ($base + '/one') }
    Pass-Step $step

    $step = 'switch second tab retains URL'
    [ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture Two')
    Wait-Until $step { Address-Is ($base + '/two') }
    Pass-Step $step

    $step = 'actual CEF download via address field and file SHA256'
    if (Find-VerifiedDownload) { throw 'Fixture download already exists before click.' }
    $beforeDownload = Completed '/download'
    [ChromeRustQaWin32]::Navigate($root,$owner,($base + '/download'))
    Wait-Until $step { (Completed '/download') -gt $beforeDownload -and (Find-VerifiedDownload) }
    # Keep the original hidden-panel transfer. Now require the browser's real
    # event-confirmed terminal model via its visible Downloads row, rather than
    # guessing that a fixed sleep is enough after the file reaches disk.
    if([ChromeRustQaWin32]::DownloadsPanelState($root,$owner) -ne 'NONE'){throw 'Expected closed panel after fixture transfer.'}
    [ChromeRustQaWin32]::ClickStatic($root,$owner,19)
    Wait-Until 'native fixture-1m download terminal state and verified SHA' {
        [ChromeRustQaWin32]::DownloadsPanelState($root,$owner) -eq 'DOWNLOADS' -and
        [bool]([ChromeRustQaWin32]::DownloadCaption($root,$owner,'fixture-1m.bin','Готово')) -and (Find-VerifiedDownload)
    }
    $terminalCaption=[ChromeRustQaWin32]::DownloadCaption($root,$owner,'fixture-1m.bin','Готово')
    if(!$terminalCaption -or !(Find-VerifiedDownload)){throw 'Terminal row or verified fixture changed before close.'}
    Pass-Step $step @{terminal_caption=$terminalCaption;file_sha_verified=$true;bytes=1048576;http_completed=$true}

    $step = 'close active second tab returns to first'
    [ChromeRustQaWin32]::ClickStatic($root,$owner,19)
    Wait-Until 'native Downloads panel closed; original two owned fixture tabs retained' {
        [ChromeRustQaWin32]::DownloadsPanelState($root,$owner) -eq 'NONE' -and
        [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One') -eq 1 -and
        [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture Two') -eq 1 -and
        [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 4
    }
    [ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture Two')
    Wait-Until 'actual original second fixture address before close' { Address-Is ($base+'/two') }
    # Actual tab X exactly once. Never bypass active-transfer or lifecycle guard.
    [ChromeRustQaWin32]::CloseFixtureTab($root,$owner,'Fixture Two')
    Wait-Until $step {
        (Address-Is ($base + '/one')) -and
        [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One') -eq 1 -and
        [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture Two') -eq 0 -and
        [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 2 -and
        [ChromeRustQaWin32]::DownloadsPanelState($root,$owner) -eq 'NONE'
    }
    $Browser.Refresh()
    if ($Browser.HasExited) { throw 'Closing second tab exited whole app.' }
    Pass-Step $step @{actual_fixture_tab_closed=$true;original_address_retained=$true;terminal_caption=$terminalCaption;remaining_tabs=1;panel_closed=$true}
    [pscustomobject]@{ status='PASS'; steps=$steps.ToArray(); note='Existing smoke still verifies normal host exit separately.' } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $resultFile -Encoding utf8
} catch {
    $reason=$_.Exception.Message
    $failure=Failure-Snapshot
    Write-Host ('Extended failure state (exact owned synthetic fixture only): '+($failure|ConvertTo-Json -Depth 4 -Compress))
    $steps.Add([pscustomobject]@{ test=$step; result='FAIL'; error=$reason; evidence=$failure })
    [pscustomobject]@{ status='FAIL'; steps=$steps.ToArray(); note='No global input, fallback navigation, forced close or retry used.' } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $resultFile -Encoding utf8
    throw
}
