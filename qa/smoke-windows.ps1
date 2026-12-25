param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [string]$Python = 'python',
    [switch]$Manual,
    [switch]$Extended,
    [switch]$SessionRestart,
    [switch]$Downloads,
    [switch]$Media,
    [int]$StartupSeconds = 20
)
$ErrorActionPreference = 'Stop'
if ($Manual -and ($Extended -or $SessionRestart -or $Downloads -or $Media)) { throw '-Manual cannot be combined with automated control/restart checks.' }
if ($env:OS -ne 'Windows_NT') { throw 'Windows smoke requires Windows.' }
$exePath = (Resolve-Path -LiteralPath $Exe).Path
$bundle = Split-Path -Parent $exePath
if ((Split-Path -Leaf $exePath) -ne 'chrome-rust.exe') { throw 'Select the bundled chrome-rust.exe bootstrap.' }
$required = @('chrome-rust.exe','chrome-rust.dll','libcef.dll','chrome_elf.dll','icudtl.dat','v8_context_snapshot.bin','resources.pak','locales/en-US.pak')
$manifestPath = Join-Path $bundle 'SHA256SUMS.json'
if (!(Test-Path -LiteralPath $manifestPath -PathType Leaf)) { throw 'Missing CEF bundle checksum manifest.' }
$bundleManifest = Get-Content -LiteralPath $manifestPath -Raw | ConvertFrom-Json
if ($bundleManifest.cef_version -ne '158.0.7+g8900448+chromium-158.0.8127.108') { throw 'Unexpected CEF runtime version.' }
if ($bundleManifest.cef_archive.sha256 -ne '023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af') { throw 'Unexpected CEF source archive hash.' }
$entries = @($bundleManifest.files.PSObject.Properties)
foreach ($name in $required) {
    if ($name -notin $entries.Name) { throw "Missing CEF manifest entry: $name" }
}
$bundlePrefix = [IO.Path]::GetFullPath($bundle).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
foreach ($entry in $entries) {
    $relative = $entry.Name
    if ([IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or $relative -match '(^|/)\.\.(/|$)|:') { throw 'Unsafe manifest path.' }
    $local = [IO.Path]::GetFullPath((Join-Path $bundle $relative))
    if (!$local.StartsWith($bundlePrefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'Manifest path escaped bundle.' }
    $file = Get-Item -LiteralPath $local
    if ($file.PSIsContainer -or $file.Length -ne $entry.Value.bytes -or (Get-FileHash -LiteralPath $local -Algorithm SHA256).Hash -ne $entry.Value.sha256) {
        throw "CEF bundle checksum mismatch: $relative"
    }
}
$actualPaths = @(Get-ChildItem -LiteralPath $bundle -File -Recurse -Force | ForEach-Object {
    $_.FullName.Substring($bundlePrefix.Length).Replace('\','/')
})
$expectedPaths = @($entries.Name) + 'SHA256SUMS.json'
if (@(Compare-Object @($expectedPaths | Sort-Object) @($actualPaths | Sort-Object)).Count -ne 0) { throw 'Unexpected/missing bundled files.' }
Write-Host "Verified CEF bundle: $($entries.Count) files"

$fixtureName = if ($Media) { 'media_fixture.py' } else { 'fixture_server.py' }
$fixturePath = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot $fixtureName)).Path
$pythonCommand = (Get-Command $Python -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
if ([string]::IsNullOrWhiteSpace($pythonCommand)) { throw 'Python application not found.' }
$qa = Join-Path ([System.IO.Path]::GetTempPath()) ('ChromeRust-QA-' + [Guid]::NewGuid().ToString('N'))
$profile = Join-Path $qa 'profile'
$downloadDirectory = Join-Path $qa 'downloads'
$ready = Join-Path $qa 'manifest.json'
$log = Join-Path $qa 'requests.jsonl'
New-Item -ItemType Directory -Path $profile,$downloadDirectory -Force | Out-Null
$server = $null
$browser = $null
$passed = $false
try {
    $server = Start-Process -FilePath $pythonCommand -ArgumentList @('-B',('"' + $fixturePath + '"'),'--ready-file',('"' + $ready + '"'),'--log',('"' + $log + '"')) -WindowStyle Hidden -PassThru
    $deadline = (Get-Date).AddSeconds($StartupSeconds)
    while (!(Test-Path -LiteralPath $ready)) {
        $server.Refresh()
        if ($server.HasExited -or (Get-Date) -ge $deadline) { throw 'Fixture did not bind in time.' }
        Start-Sleep -Milliseconds 100
    }
    $manifest = Get-Content -LiteralPath $ready -Raw | ConvertFrom-Json
    if ($manifest.base_url -notmatch '^http://127\.0\.0\.1:[0-9]+$') { throw 'Invalid fixture URL.' }
    $startUrl = [string]$manifest.start_url
    $browser = Start-Process -FilePath $exePath -ArgumentList @('--profile-dir', ('"' + $profile + '"'), '--download-dir', ('"' + $downloadDirectory + '"'), '--start-url', $startUrl) -WorkingDirectory $bundle -PassThru
    $deadline = (Get-Date).AddSeconds($StartupSeconds)
    $readyWindow = $false
    while ((Get-Date) -lt $deadline) {
        $browser.Refresh()
        if ($browser.HasExited) { throw "Browser exited during startup: $($browser.ExitCode)" }
        if ($browser.MainWindowHandle -ne 0 -and (Test-Path -LiteralPath $log)) {
            $requests = @(Get-Content -LiteralPath $log | ForEach-Object { try { $_ | ConvertFrom-Json } catch {} })
            $loaded = $requests | Where-Object { $_.route -eq '/one' -and $_.method -eq 'GET' -and $_.status -eq 200 -and $_.completed -eq $true }
            $scriptReady = $requests | Where-Object { $_.route -eq '/render-ready' -and $_.method -eq 'GET' -and $_.status -eq 204 -and $_.completed -eq $true }
            if ($loaded -and $scriptReady) {
                $readyWindow = $true; break
            }
        }
        Start-Sleep -Milliseconds 100
    }
    if (!$readyWindow) { throw 'No browser window + successful local /one and JavaScript render-ready request within timeout.' }
    Write-Host "Startup smoke: PASS (window + completed /one response + renderer JavaScript callback). Real page paint still requires visual QA."
    Write-Host "EXE: $exePath SHA256: $((Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash)"
    Write-Host "QA directory: $qa"
    Write-Host "Loopback fixture: $($manifest.base_url)"
    if ($Extended) {
        & (Join-Path $PSScriptRoot 'extended-controls.ps1') -Browser $browser -Manifest $manifest -RequestLog $log -DownloadDirectory $downloadDirectory -QaDirectory $qa -TimeoutSeconds 45
    }
    if ($Downloads) {
        & (Join-Path $PSScriptRoot 'download-controls.ps1') -Browser $browser -Manifest $manifest -RequestLog $log -DownloadDirectory $downloadDirectory -QaDirectory $qa -TimeoutSeconds 90
    }
    if ($Media) {
        & (Join-Path $PSScriptRoot 'media-controls.ps1') -Browser $browser -Manifest $manifest -RequestLog $log -DownloadDirectory $downloadDirectory -QaDirectory $qa -TimeoutSeconds 45
    }
    if ($SessionRestart) {
        & (Join-Path $PSScriptRoot 'session-restart.ps1') -Browser $browser -Manifest $manifest -RequestLog $log -ProfileDirectory $profile -DownloadDirectory $downloadDirectory -QaDirectory $qa -Exe $exePath -TimeoutSeconds 60
    } elseif ($Manual) {
        Write-Host 'Run manual checklist in qa/README.md. Quit browser normally when done.'
        Read-Host 'Press Enter after manually closing browser'
        $browser.Refresh()
        if (!$browser.HasExited) { throw 'Manual stage did not close the browser.' }
    } else {
        if (!$browser.CloseMainWindow()) { throw 'Browser refused normal window close.' }
        if (!$browser.WaitForExit(45000)) { throw 'Browser did not exit after normal window close.' }
    }
    $browser.Refresh()
    if ($browser.ExitCode -ne 0) { throw "Browser exit code $($browser.ExitCode)" }
    if (!(Test-Path -LiteralPath (Join-Path $profile 'chrome-rust.lock') -PathType Leaf) -or
        !(Test-Path -LiteralPath (Join-Path $profile 'CEF') -PathType Container)) {
        throw 'Expected isolated app/CEF profile missing.'
    }
    $session = Get-Content -LiteralPath (Join-Path $profile 'session.json') -Raw | ConvertFrom-Json
    if (!$session.tabs -or $session.active -lt 0 -or $session.active -ge $session.tabs.Count -or
        (!$Manual -and $session.tabs[$session.active].url -ne $startUrl)) {
        $actualUrl = if ($session.tabs -and $session.active -ge 0 -and $session.active -lt $session.tabs.Count) { [string]$session.tabs[$session.active].url } else { '' }
        if (!$actualUrl.StartsWith([string]$manifest.base_url,[StringComparison]::Ordinal)) { $actualUrl='[nonfixture or absent]' }
        throw "Expected active loopback session did not persist. tabs=$($session.tabs.Count), active=$($session.active), URL=$actualUrl"
    }
    Write-Host 'Isolated session persistence: PASS'
    $passed = $true
    Write-Host 'Normal exit: PASS. Retaining isolated QA evidence.'
} catch {
    Write-Host "QA failure location: $($_.ScriptStackTrace)"
    throw
} finally {
    if ($browser) {
        $browser.Refresh()
        if (!$browser.HasExited) {
            # Never kill unrelated user-owned processes or CEF profiles by image name.
            [void]$browser.CloseMainWindow()
            if (!$browser.WaitForExit(10000)) { Stop-Process -Id $browser.Id -Force -ErrorAction SilentlyContinue }
        }
    }
    if ($server) {
        $server.Refresh()
        if (!$server.HasExited) { Stop-Process -Id $server.Id -ErrorAction SilentlyContinue }
    }
    Write-Host "QA result: $(if ($passed) { if ($SessionRestart) {'PASS session restart/exit'} elseif ($Media) {'PASS media/exit'} elseif ($Downloads) {'PASS downloads/exit'} elseif ($Extended) {'PASS extended/exit'} else {'PASS startup/exit only'} } else {'FAIL'}). Evidence: $qa"
}
