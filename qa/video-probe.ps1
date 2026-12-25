param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [string]$Python = 'python',
    [int]$TimeoutSeconds = 45
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Video probe requires Windows.' }
if ($TimeoutSeconds -lt 20 -or $TimeoutSeconds -gt 90) { throw 'Invalid timeout.' }
$exePath = (Resolve-Path -LiteralPath $Exe).Path
if ((Split-Path -Leaf $exePath) -ne 'chrome-rust.exe') { throw 'Select verified bundled chrome-rust.exe.' }
$bundle = Split-Path -Parent $exePath
$bundleManifest = Get-Content -LiteralPath (Join-Path $bundle 'SHA256SUMS.json') -Raw | ConvertFrom-Json
if ($bundleManifest.cef_version -ne '158.0.7+g8900448+chromium-158.0.8127.108') { throw 'Unexpected CEF runtime version.' }
foreach ($name in @('chrome-rust.exe','chrome-rust.dll','libcef.dll','chrome_elf.dll')) {
    $expected=$bundleManifest.files.PSObject.Properties[$name].Value
    $file=Get-Item -LiteralPath (Join-Path $bundle $name)
    if (!$expected -or $file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $file.Length -ne $expected.bytes -or (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash -ne $expected.sha256) {
        throw "Unexpected verified CEF component: $name"
    }
}
$pythonCommand = (Get-Command $Python -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
$qaRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$qa = Join-Path $qaRoot ('ChromeRust-QA-Video-' + [Guid]::NewGuid().ToString('N'))
$profile = Join-Path $qa 'profile'
$downloads = Join-Path $qa 'downloads'
$ready = Join-Path $qa 'manifest.json'
$log = Join-Path $qa 'requests.jsonl'
$resultFile = Join-Path $qa 'video-probe.json'
New-Item -ItemType Directory -Path $profile,$downloads -Force | Out-Null
Write-Host "Video artifact directory: $qa"
$server = $null
$browser = $null
$result = [ordered]@{ result='FAIL'; fixture='silent VP9 1280x720 30fps'; active_decoder='unknown';
    app_version=$bundleManifest.app_version; app_dll_sha256=(Get-FileHash -LiteralPath (Join-Path $bundle 'chrome-rust.dll') -Algorithm SHA256).Hash.ToLowerInvariant();
    limitation='Loopback receipt times are observed by local server, not exact decoder timestamps. Completed media response may be a byte range. Frame callbacks demonstrate render progress, not actual hardware decode, CPU/GPU load or internet/YouTube switching speed.' }
try {
    $fixture = Join-Path $PSScriptRoot 'video_fixture.py'
    $server = Start-Process -FilePath $pythonCommand -ArgumentList @('-B', ('"' + $fixture + '"'),
        '--ready-file', ('"' + $ready + '"'), '--log', ('"' + $log + '"')) -WindowStyle Hidden -PassThru
    $deadline = (Get-Date).AddSeconds(120)
    while (!(Test-Path -LiteralPath $ready)) {
        $server.Refresh()
        if ($server.HasExited -or (Get-Date) -ge $deadline) { throw 'Video fixture did not generate/bind.' }
        Start-Sleep -Milliseconds 100
    }
    $manifest = Get-Content -LiteralPath $ready -Raw | ConvertFrom-Json
    if ($manifest.result -eq 'SKIP') {
        if ($manifest.reason -notin @('ffmpeg not preinstalled', 'preinstalled ffmpeg has no libvpx-vp9 encoder')) { throw 'Unexpected skip.' }
        $result.result = 'SKIP'
        $result.reason = [string]$manifest.reason
        Write-Host "Video probe: SKIP ($($manifest.reason))"
        return
    }
    $base = [string]$manifest.base_url
    if ($manifest.result -ne 'READY' -or $base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or
        $manifest.codec -ne 'VP9' -or
        $manifest.width -ne 1280 -or $manifest.height -ne 720 -or $manifest.fps -ne 30 -or
        $manifest.duration -ne 15 -or $manifest.silent -ne $true) {
        throw 'Unexpected loopback video fixture manifest.'
    }
    foreach ($stream in @('a','b')) {
        $definition = $manifest.streams.PSObject.Properties[$stream].Value
        if (!$definition -or $definition.page -ne ($base+'/video-proof/'+$stream) -or
            $definition.sha256 -notmatch '^[0-9a-f]{64}$' -or
            $definition.size_bytes -lt 1024 -or $definition.size_bytes -gt 16777216) { throw 'Unexpected stream definition.' }
    }
    if ($manifest.streams.a.sha256 -eq $manifest.streams.b.sha256) { throw 'Expected distinct streams.' }
    if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
    $coldStart = [DateTime]::UtcNow
    $browser = Start-Process -FilePath $exePath -ArgumentList @('--profile-dir', ('"' + $profile + '"'),
        '--download-dir', ('"' + $downloads + '"'), '--start-url', $manifest.streams.a.page) -WorkingDirectory $bundle -PassThru
    $owner = [uint32]$browser.Id
    $started = $browser.StartTime.ToUniversalTime()
    $root = [IntPtr]::Zero
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $browser.Refresh()
        if ($browser.HasExited -or $browser.StartTime.ToUniversalTime() -ne $started) { throw 'Owned browser exited during video startup.' }
        if ($browser.MainWindowHandle -ne 0) {
            $root = [IntPtr]$browser.MainWindowHandle
            [ChromeRustQaWin32]::ValidateRoot($root, $owner)
            break
        }
        Start-Sleep -Milliseconds 150
    }
    if ($root -eq [IntPtr]::Zero) { throw 'Owned host window missing.' }
    function Wait-Proof([string]$Stream,[DateTime]$PhaseStart) {
        $definition = $manifest.streams.PSObject.Properties[$Stream].Value
        $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
        while ((Get-Date) -lt $deadline) {
            $browser.Refresh()
            if ($browser.HasExited -or $browser.StartTime.ToUniversalTime() -ne $started) { throw 'Owned browser exited during video probe.' }
            [ChromeRustQaWin32]::ValidateRoot($root,$owner)
            if ([ChromeRustQaWin32]::Address($root,$owner) -eq $definition.page -and (Test-Path -LiteralPath $log)) {
                try {
                    $rows = @(Get-Content -LiteralPath $log -ErrorAction Stop | ForEach-Object { try { $_ | ConvertFrom-Json -ErrorAction Stop } catch {} })
                } catch { Start-Sleep -Milliseconds 150; continue }
                $events = @($rows | Where-Object { $_.route -eq ('/video-proof-event/'+$Stream) -and $_.page_id })
                $ids = @($events | Select-Object -ExpandProperty page_id -Unique)
                if ($ids.Count -gt 1) { throw 'Video page was recreated.' }
                if (@($events | Where-Object { $_.event -eq 'error' }).Count -gt 0) { throw 'Renderer reported video or default autoplay failure.' }
                $frames = @($events | Where-Object { $_.event -eq 'frame' -and !$_.paused -and !$_.hidden -and
                    $_.width -eq 1280 -and $_.height -eq 720 } | Sort-Object -Property sequence)
                $readyEvent = @($events | Where-Object { $_.event -eq 'ready' } | Sort-Object -Property sequence | Select-Object -First 1)
                $pageStart = @($rows | Where-Object { $_.route -eq ('/video-proof/'+$Stream) -and $_.method -eq 'GET' -and
                    $_.status -eq 200 -and $_.phase -eq 'start' } | Select-Object -First 1)
                $mediaStart = @($rows | Where-Object { $_.route -eq ('/video-proof.webm/'+$Stream) -and $_.method -eq 'GET' -and
                    $_.status -in @(200,206) -and $_.phase -eq 'start' } | Select-Object -First 1)
                if ($frames.Count -ge 2 -and $readyEvent.Count -eq 1 -and $pageStart.Count -eq 1 -and $mediaStart.Count -eq 1) {
                    $first=$frames[0]; $last=$frames[-1]
                    $pageFinish = @($rows | Where-Object { $_.request_id -eq $pageStart[0].request_id -and $_.phase -eq 'finish' -and $_.completed } | Select-Object -First 1)
                    $mediaFinish = @($rows | Where-Object { $_.route -eq ('/video-proof.webm/'+$Stream) -and $_.method -eq 'GET' -and
                        $_.status -in @(200,206) -and $_.phase -eq 'finish' -and $_.completed } | Select-Object -First 1)
                    if ($pageFinish.Count -eq 1 -and $mediaFinish.Count -eq 1 -and
                        ($last.media - $first.media) -ge 2.5 -and ($last.seconds - $first.seconds) -ge 2.5 -and
                        ($last.presented - $first.presented) -ge 30 -and ($last.total - $first.total) -ge 30 -and
                        $last.dropped -ge $first.dropped -and $last.dropped -le $last.total) {
                        $ms = { param($row) [Math]::Round(([DateTime]::Parse($row.time_utc).ToUniversalTime()-$PhaseStart).TotalMilliseconds,1) }
                        return [pscustomobject]@{
                            stream=$Stream; width=$last.width; height=$last.height;
                            page_request_start_ms=(& $ms $pageStart[0]); page_response_completed_ms=(& $ms $pageFinish[0]);
                            renderer_ready_ms=(& $ms $readyEvent[0]); media_first_request_ms=(& $ms $mediaStart[0]);
                            media_first_completed_response_ms=(& $ms $mediaFinish[0]); first_observed_frame_ms=(& $ms $first);
                            baseline_media_seconds=$first.media; final_media_seconds=$last.media;
                            baseline_timeline_seconds=$first.seconds; final_timeline_seconds=$last.seconds;
                            presented_frames_delta=($last.presented-$first.presented);
                            total_frames_delta=($last.total-$first.total);
                            dropped_frames_delta=($last.dropped-$first.dropped);
                            report_count=$frames.Count; fixture_sha256=[string]$definition.sha256 }
                    }
                }
            }
            Start-Sleep -Milliseconds 150
        }
        throw "No advancing native-owned foreground VP9 frame and timeline proof for stream $Stream."
    }
    $cold = Wait-Proof 'a' $coldStart
    $warmStart = [DateTime]::UtcNow
    [ChromeRustQaWin32]::Navigate($root,$owner,$manifest.streams.b.page)
    $warm = Wait-Proof 'b' $warmStart
    $result.proofs = @($cold,$warm)
    if (!$browser.CloseMainWindow() -or !$browser.WaitForExit(45000) -or $browser.ExitCode -ne 0) { throw 'Owned browser failed normal exit.' }
    $result.result = 'PASS'
    Write-Host "Video probe: PASS, cold and warm distinct streams advanced; active decoder unknown."
} catch {
    $result.reason = $_.Exception.Message
    throw
} finally {
    $result | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $resultFile -Encoding UTF8
    if ($browser) {
        $browser.Refresh()
        if (!$browser.HasExited) { [void]$browser.CloseMainWindow(); if (!$browser.WaitForExit(3000)) { $browser.Kill() } }
        $browser.Dispose()
    }
    if ($server) {
        $server.Refresh()
        if (!$server.HasExited) { $server.Kill() }
        $server.Dispose()
    }
}
