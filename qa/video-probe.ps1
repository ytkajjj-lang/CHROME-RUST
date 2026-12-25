param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [string]$Python = 'python',
    [int]$TimeoutSeconds = 45,
    [switch]$Matrix
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'video-timing.ps1')
if ($env:OS -ne 'Windows_NT') { throw 'Video probe requires Windows.' }
if ($Matrix -and ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted')) { throw 'Video matrix requires disposable hosted Windows CI.' }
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
if ($Matrix) {
    $result.suite='matrix'
    $result.fixture='silent synthetic low-complexity VP9/AV1 1080p30 and 2160p30'
    $result.limitation='Actual intrinsic codec/dimensions, visible frame callbacks, timeline and owned process-tree counters on one hosted Windows runner. Low-complexity moving synthetic clips; no physical 4K display, YouTube, hardware decode, gaming FPS or target-PC performance claim.'
    $result.proofs=[Collections.Generic.List[object]]::new()
    $result.switches=[Collections.Generic.List[object]]::new()
    $result.background_observations=[Collections.Generic.List[object]]::new()
    $result.resource_snapshots=[Collections.Generic.List[object]]::new()
    $result.cpu_intervals=[Collections.Generic.List[object]]::new()
    $result.capability_failures=[Collections.Generic.List[object]]::new()
    $result.decoder_observations=[Collections.Generic.List[object]]::new()
}
try {
    $fixture = Join-Path $PSScriptRoot 'video_fixture.py'
    $fixtureArguments=@('-B', ('"' + $fixture + '"'), '--ready-file', ('"' + $ready + '"'), '--log', ('"' + $log + '"'))
    if ($Matrix) { $fixtureArguments += '--matrix' }
    $server = Start-Process -FilePath $pythonCommand -ArgumentList $fixtureArguments -WindowStyle Hidden -PassThru
    $deadline = (Get-Date).AddSeconds(120)
    while (!(Test-Path -LiteralPath $ready)) {
        $server.Refresh()
        if ($server.HasExited -or (Get-Date) -ge $deadline) { throw 'Video fixture did not generate/bind.' }
        Start-Sleep -Milliseconds 100
    }
    $manifest = Get-Content -LiteralPath $ready -Raw | ConvertFrom-Json
    if ($manifest.result -eq 'SKIP') { throw 'Pinned local VP9 video proof must not skip.' }
    $base = [string]$manifest.base_url
    if ($manifest.result -ne 'READY' -or $base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or
        $manifest.fps -ne 30 -or $manifest.duration -ne 15 -or $manifest.silent -ne $true) {
        throw 'Unexpected loopback video fixture manifest.'
    }
    if ($Matrix) {
        if ($manifest.suite -ne 'matrix' -or $manifest.codec -ne 'VP9+AV1' -or $manifest.loop -ne $true) { throw 'Unexpected HD/4K fixture suite.' }
        $streams=@('vp9-1080p','vp9-2160p','av1-1080p','av1-2160p')
    } else {
        if ($manifest.codec -ne 'VP9' -or $manifest.width -ne 1280 -or $manifest.height -ne 720) { throw 'Unexpected pinned 720p VP9 manifest.' }
        $streams=@('a','b')
    }
    if ($manifest.streams.PSObject.Properties.Name.Count -ne $streams.Count) { throw 'Unexpected video stream count.' }
    foreach ($stream in $streams) {
        $definition = $manifest.streams.PSObject.Properties[$stream].Value
        if (!$definition -or $definition.page -ne ($base+'/video-proof/'+$stream) -or
            $definition.sha256 -notmatch '^[0-9a-f]{64}$' -or
            $definition.size_bytes -lt 1024 -or $definition.size_bytes -gt $(if($Matrix){131072}else{16777216})) { throw 'Unexpected stream definition.' }
        if ($Matrix) {
            $parts=$stream -split '-';$codec=$parts[0].ToUpperInvariant();$width=if($parts[1] -eq '1080p'){1920}else{3840};$height=if($width -eq 1920){1080}else{2160}
            if ($definition.codec -ne $codec -or $definition.width -ne $width -or $definition.height -ne $height -or $definition.title -ne "Fixture $codec $($parts[1])") { throw 'Unexpected matrix codec, intrinsic resolution or owned title.' }
        }
    }
    $hashes=@($streams | ForEach-Object {$manifest.streams.PSObject.Properties[$_].Value.sha256} | Select-Object -Unique)
    if ($hashes.Count -ne $streams.Count) { throw 'Expected distinct streams.' }
    if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
    $coldStart = [DateTime]::UtcNow
    $browser = Start-Process -FilePath $exePath -ArgumentList @('--profile-dir', ('"' + $profile + '"'),
        '--download-dir', ('"' + $downloads + '"'), '--start-url', $manifest.streams.PSObject.Properties[$streams[0]].Value.page) -WorkingDirectory $bundle -PassThru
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
        $width=if($Matrix){[int]$definition.width}else{1280};$height=if($Matrix){[int]$definition.height}else{720}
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
                $errors=@($events | Where-Object { $_.event -eq 'error' })
                if ($errors.Count -gt 0) {
                    if ($Matrix) {
                        $result.capability_failures.Add([pscustomobject]@{stream=$Stream;support=$errors[0].codec_support;media_error_code=$errors[0].media_error_code;status='FAIL';note='Unsupported or failed source requires separate exact CEF capability diagnosis; never counted as playback.'})
                    }
                    throw "Renderer reported video or default autoplay failure ($Stream)."
                }
                $frames = @($events | Where-Object { $_.event -eq 'frame' -and !$_.paused -and !$_.hidden -and
                    $_.width -eq $width -and $_.height -eq $height } | Sort-Object -Property sequence)
                $readyEvent = @($events | Where-Object { $_.event -eq 'ready' } | Sort-Object -Property sequence | Select-Object -First 1)
                $pageStart = @($rows | Where-Object { $_.route -eq ('/video-proof/'+$Stream) -and $_.method -eq 'GET' -and
                    $_.status -eq 200 -and $_.phase -eq 'start' } | Select-Object -First 1)
                $mediaStart = @($rows | Where-Object { $_.route -eq ('/video-proof.webm/'+$Stream) -and $_.method -eq 'GET' -and
                    $_.status -in @(200,206) -and $_.phase -eq 'start' } | Select-Object -First 1)
                if ($frames.Count -ge 2 -and $readyEvent.Count -eq 1 -and $pageStart.Count -eq 1 -and $mediaStart.Count -eq 1) {
                    $observedFirst=$frames[0]
                    # The baseline 720p clips never loop. In the matrix keep
                    # measurements in one continuous intrinsic timeline segment.
                    $sample=if($Matrix){@(Latest-ContinuousFrames $frames)}else{$frames}
                    $first=$sample[0]; $last=$sample[-1]
                    $pageFinish = @($rows | Where-Object { $_.request_id -eq $pageStart[0].request_id -and $_.phase -eq 'finish' -and $_.completed } | Select-Object -First 1)
                    $mediaFinish = @($rows | Where-Object { $_.route -eq ('/video-proof.webm/'+$Stream) -and $_.method -eq 'GET' -and
                        $_.status -in @(200,206) -and $_.phase -eq 'finish' -and $_.completed } | Select-Object -First 1)
                    if ($sample.Count -ge 2 -and $pageFinish.Count -eq 1 -and $mediaFinish.Count -eq 1 -and
                        ($last.media - $first.media) -ge 2.5 -and ($last.seconds - $first.seconds) -ge 2.5 -and
                        ($last.presented - $first.presented) -ge 30 -and ($last.total - $first.total) -ge 30 -and
                        $last.dropped -ge $first.dropped -and $last.dropped -le $last.total) {
                        $ms = { param($row) Get-VideoElapsedMilliseconds $row.time_utc $PhaseStart (($TimeoutSeconds*2+10)*1000) }
                        $observation=[ordered]@{
                            stream=$Stream; width=$last.width; height=$last.height;
                            page_request_start_ms=(& $ms $pageStart[0]); page_response_completed_ms=(& $ms $pageFinish[0]);
                            renderer_ready_ms=(& $ms $readyEvent[0]); media_first_request_ms=(& $ms $mediaStart[0]);
                            media_first_completed_response_ms=(& $ms $mediaFinish[0]); first_observed_frame_ms=(& $ms $observedFirst);
                            baseline_media_seconds=$first.media; final_media_seconds=$last.media;
                            baseline_timeline_seconds=$first.seconds; final_timeline_seconds=$last.seconds;
                            presented_frames_delta=($last.presented-$first.presented);
                            total_frames_delta=($last.total-$first.total);
                            dropped_frames_delta=($last.dropped-$first.dropped);
                            report_count=$sample.Count; fixture_sha256=[string]$definition.sha256 }
                        if($Matrix){$observation.page_id=$first.page_id;$observation.final_sequence=$last.sequence;$observation.final_presented=$last.presented;$observation.codec=$definition.codec;$observation.codec_support=$first.codec_support}
                        return [pscustomobject]$observation
                    }
                }
            }
            Start-Sleep -Milliseconds 150
        }
        throw "No advancing native-owned foreground frame and timeline proof for stream $Stream."
    }
    function Latest-ContinuousFrames($Frames) {
        # requestVideoFrameCallback mediaTime resets on an intentional fixture
        # loop; never calculate advancement across a boundary or subtract from
        # a previous active-tab interval.
        $first=0
        for($i=1;$i -lt $Frames.Count;$i++){
            if($Frames[$i].media -lt $Frames[$i-1].media -or $Frames[$i].seconds -lt $Frames[$i-1].seconds){$first=$i}
        }
        if($Frames.Count -gt 0){return @($Frames[$first..($Frames.Count-1)])}
    }
    function Wait-ActiveFrames([string]$Stream,[string]$PageId,[DateTime]$After,[double]$MinimumSeconds,[int]$MinimumFrames,[int]$ExpectedButtons) {
        $definition=$manifest.streams.PSObject.Properties[$Stream].Value
        $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
        while((Get-Date) -lt $deadline) {
            $browser.Refresh()
            if($browser.HasExited -or $browser.StartTime.ToUniversalTime() -ne $started){throw 'Owned browser exited during active video measurement.'}
            [ChromeRustQaWin32]::ValidateRoot($root,$owner)
            if([ChromeRustQaWin32]::Address($root,$owner) -ne $definition.page -or [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -ne $ExpectedButtons){Start-Sleep -Milliseconds 150;continue}
            try{$rows=@(Get-Content -LiteralPath $log -ErrorAction Stop | ForEach-Object {try{$_|ConvertFrom-Json -ErrorAction Stop}catch{}})}catch{Start-Sleep -Milliseconds 150;continue}
            $events=@($rows|Where-Object {$_.route -eq ('/video-proof-event/'+$Stream) -and $_.page_id})
            $ids=@($events|Select-Object -ExpandProperty page_id -Unique)
            if($ids.Count -ne 1 -or $ids[0] -ne $PageId){throw 'Video page identity changed after tab switch.'}
            if(@($events|Where-Object {$_.event -eq 'error'}).Count){throw 'Video error after tab switch.'}
            $gets=@($rows|Where-Object {$_.route -eq ('/video-proof/'+$Stream) -and $_.method -eq 'GET' -and $_.phase -eq 'finish' -and $_.completed -and $_.status -eq 200})
            if($gets.Count -ne 1){throw 'Original video document was reloaded.'}
            $frames=@($events|Where-Object {$_.event -eq 'frame' -and !$_.paused -and !$_.hidden -and $_.width -eq $definition.width -and $_.height -eq $definition.height -and (Convert-VideoTimestampUtc $_.time_utc) -ge $After}|Sort-Object sequence)
            $sample=@(Latest-ContinuousFrames $frames)
            if($sample.Count -ge 2){
                $a=$sample[0];$b=$sample[-1]
                if(($b.media-$a.media) -ge $MinimumSeconds -and ($b.seconds-$a.seconds) -ge $MinimumSeconds -and ($b.presented-$a.presented) -ge $MinimumFrames -and ($b.total-$a.total) -ge $MinimumFrames -and $b.dropped -ge $a.dropped -and $b.dropped -le $b.total){
                    return [pscustomobject]@{stream=$Stream;page_id=$PageId;width=$b.width;height=$b.height;first_observed_frame_ms=(Get-VideoElapsedMilliseconds $a.time_utc $After (($TimeoutSeconds+5)*1000));media_advance_seconds=($b.media-$a.media);timeline_advance_seconds=($b.seconds-$a.seconds);presented_frames_delta=($b.presented-$a.presented);total_frames_delta=($b.total-$a.total);dropped_frames_delta=($b.dropped-$a.dropped);report_count=$sample.Count;first_sequence=$a.sequence;last_sequence=$b.sequence;page_gets=$gets.Count}
                }
            }
            Start-Sleep -Milliseconds 150
        }
        throw "No fresh consecutive frame/timeline proof from original active tab ($Stream)."
    }
    function Observe-BackgroundVideo($Previous,[DateTime]$From,[DateTime]$Until) {
        # Called while the next exact video tab is active, immediately before
        # switching back. No extra pause, focus change or forced media policy.
        try {
            $rows=@(Get-Content -LiteralPath $log -ErrorAction Stop | ForEach-Object {try{$_|ConvertFrom-Json -ErrorAction Stop}catch{}})
            $frames=@($rows|Where-Object {$_.route -eq ('/video-proof-event/'+$Previous.stream) -and $_.page_id -eq $Previous.page_id -and $_.event -eq 'frame' -and (Convert-VideoTimestampUtc $_.time_utc) -ge $From -and (Convert-VideoTimestampUtc $_.time_utc) -le $Until}|Sort-Object sequence)
            $sample=@(Latest-ContinuousFrames $frames)
            $advance=if($sample.Count -ge 2){[Math]::Round($sample[-1].media-$sample[0].media,3)}else{$null}
            $presented=if($sample.Count -ge 2){$sample[-1].presented-$sample[0].presented}else{$null}
            return [pscustomobject]@{stream=$Previous.stream;status=$(if($frames.Count){'RECEIPTS_OBSERVED'}else{'NO_FRAME_RECEIPTS'});native_next_tab_active=$true;receipt_window_seconds=[Math]::Round(($Until-$From).TotalSeconds,3);frame_receipts=$frames.Count;page_hidden_true=@($frames|Where-Object {$_.hidden}).Count;page_hidden_false=@($frames|Where-Object {!$_.hidden}).Count;continuous_media_advance_seconds=$advance;presented_frames_delta=$presented;limitation='Server receipts during native next-tab navigation/active playback, not exact background decoder timing. A hidden or throttled document may yield no frame receipts; this is descriptive only, never a playback or failure gate.'}
        }catch{return [pscustomobject]@{stream=$Previous.stream;status='UNAVAILABLE';limitation='Background fixture receipt observation unavailable; no playback claim.'}}
    }
    function Observe-Decoder($Definition,[string]$Stream,[string]$PageId) {
        # Invoke the actual read-only Settings button, after completing the
        # native visible-frame + single-tab resource interval. Never alter GPU,
        # codec, autoplay, DOM or input policy to manufacture an observation.
        if(![ChromeRustQaWin32]::SettingsPanelOpen($root,$owner)){[ChromeRustQaWin32]::ToggleSettingsPanel($root,$owner)}
        $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
        while(![ChromeRustQaWin32]::SettingsPanelOpen($root,$owner)){if((Get-Date) -ge $deadline){throw 'Owned Settings panel did not open.'};Start-Sleep -Milliseconds 150}
        [ChromeRustQaWin32]::OpenResourceCategory($root,$owner)
        [ChromeRustQaWin32]::PostVideoDiagnostic($root,$owner,$Definition.page)
        $observed=$null;$deadline=(Get-Date).AddSeconds(15)
        while((Get-Date) -lt $deadline){
            $browser.Refresh();if($browser.HasExited -or $browser.StartTime.ToUniversalTime() -ne $started){throw 'Owned browser exited during media diagnosis.'}
            $observed=[ChromeRustQaWin32]::DismissVideoDiagnostic($root,$owner,$Definition.page,$Definition.width,$Definition.height)
            if($observed){break};Start-Sleep -Milliseconds 150
        }
        if(!$observed){throw 'No exact owned GPU/Media informational dialog.'}
        $deadline=(Get-Date).AddSeconds(10)
        while(![ChromeRustQaWin32]::PrivacyModalClosed($root,$owner)){if((Get-Date) -ge $deadline){throw 'Exact informational dialog did not dismiss.'};Start-Sleep -Milliseconds 150}
        [ChromeRustQaWin32]::ToggleSettingsPanel($root,$owner)
        $deadline=(Get-Date).AddSeconds(10)
        while([ChromeRustQaWin32]::SettingsPanelOpen($root,$owner)){if((Get-Date) -ge $deadline){throw 'Owned Settings panel did not close.'};Start-Sleep -Milliseconds 150}
        # Settings and the read-only observer must not reload the actual video.
        # Verify again with fresh frames from the original visible document.
        $after=[DateTime]::UtcNow
        $continued=Wait-ActiveFrames $Stream $PageId $after 0.7 2 2
        $result.decoder_observations.Add([pscustomobject]@{stream=$Stream;status=$observed.Status;reason=$observed.Reason;player_count=$observed.PlayerCount;decoder=$observed.Decoder;platform_video_decoder=$observed.PlatformFlag;reported_size=$observed.ReportedSize;continued_playback=$continued;limitation='CEF Media observer report only; not a physical GPU counter or decoder-engine throughput.'})
        Write-Host "Video decoder observation: $Stream $($observed.Status) decoder=$($observed.Decoder) platform=$($observed.PlatformFlag) size=$($observed.ReportedSize)"
    }
    if ($Matrix) {
        $previous=$null
        foreach($stream in $streams){
            $definition=$manifest.streams.PSObject.Properties[$stream].Value
            if($previous){
                # Activate a real second native tab, navigate its owned address,
                # and require new intrinsic frames before returning to the first.
                [ChromeRustQaWin32]::ClickStatic($root,$owner,15)
                $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
                while([ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -ne 4){if((Get-Date) -ge $deadline){throw 'Owned new tab did not appear.'};Start-Sleep -Milliseconds 150}
                $phaseStart=[DateTime]::UtcNow
                [ChromeRustQaWin32]::Navigate($root,$owner,$definition.page)
            }else{$phaseStart=$coldStart}
            $proof=Wait-Proof $stream $phaseStart
            $result.proofs.Add($proof)
            Write-Host "Video matrix: PASS $stream native-visible $($proof.width)x$($proof.height), $($proof.presented_frames_delta) presented frames, first server receipt $($proof.first_observed_frame_ms) ms"
            if($previous){
                $priorDefinition=$manifest.streams.PSObject.Properties[$previous.stream].Value
                $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
                while([ChromeRustQaWin32]::TitleCount($root,$owner,$priorDefinition.title) -ne 1 -or [ChromeRustQaWin32]::TitleCount($root,$owner,$definition.title) -ne 1){if((Get-Date) -ge $deadline){throw 'Exact matrix tab titles missing.'};Start-Sleep -Milliseconds 150}
                $switchStart=[DateTime]::UtcNow
                $background=Observe-BackgroundVideo $previous $phaseStart $switchStart
                $result.background_observations.Add($background)
                Write-Host "Video matrix background (descriptive): $($previous.stream) $($background.status)"
                [ChromeRustQaWin32]::SelectTab($root,$owner,$priorDefinition.title)
                $restored=Wait-ActiveFrames $previous.stream $previous.page_id $switchStart 0.7 2 4
                $result.switches.Add($restored)
                Write-Host "Video matrix: PASS return $($previous.stream), same document and advancing visible frames"
                # Close the previous real tab; new stream becomes the sole
                # loaded tab before measuring CPU/memory, unlike the switch itself.
                [ChromeRustQaWin32]::CloseFixtureTab($root,$owner,$priorDefinition.title)
                $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
                while([ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -ne 2 -or [ChromeRustQaWin32]::Address($root,$owner) -ne $definition.page){if((Get-Date) -ge $deadline){throw 'Matrix did not restore sole target video tab.'};Start-Sleep -Milliseconds 150}
            }
            $begin=Get-OwnedResourceSnapshot $browser $started "$stream-begin"
            $result.resource_snapshots.Add($begin)
            $sample=Wait-ActiveFrames $stream $proof.page_id (Convert-VideoTimestampUtc $begin.end_utc) 2.5 30 2
            $end=Get-OwnedResourceSnapshot $browser $started "$stream-end"
            $result.resource_snapshots.Add($end)
            $interval=Get-OwnedCPUInterval $stream $begin $end
            $result.cpu_intervals.Add([pscustomobject]@{stream=$stream;continuous_playback=$sample;cpu=$interval})
            Write-Host "Video matrix measurement: $stream; private=$($end.private_bytes) working_set=$($end.working_set_bytes) matched one-core percent=$($interval.one_core_percent); synthetic local only"
            Observe-Decoder $definition $stream $proof.page_id
            $previous=$proof
        }
        if($result.proofs.Count -ne 4 -or $result.switches.Count -ne 3 -or $result.cpu_intervals.Count -ne 4 -or $result.decoder_observations.Count -ne 4){throw 'Incomplete mandatory video matrix.'}
        $result.decoder_gate=Get-VideoDecoderGate $result.decoder_observations.ToArray()
        Write-Host "Video decoder gate: $($result.decoder_gate.status) observed=$($result.decoder_gate.observed_count) not_proven=$($result.decoder_gate.not_proven_count) VP9=$($result.decoder_gate.vp9_observed)"
        if($result.decoder_gate.status -ne 'PASS'){throw 'CEF Media diagnostic never reported a genuine known decoder for any owned playing fixture.'}
    } else {
        $cold = Wait-Proof 'a' $coldStart
        $warmStart = [DateTime]::UtcNow
        [ChromeRustQaWin32]::Navigate($root,$owner,$manifest.streams.b.page)
        $warm = Wait-Proof 'b' $warmStart
        $result.proofs = @($cold,$warm)
    }
    if (!$browser.CloseMainWindow() -or !$browser.WaitForExit(45000) -or $browser.ExitCode -ne 0) { throw 'Owned browser failed normal exit.' }
    $result.result = 'PASS'
    if($Matrix){Write-Host 'Video matrix: PASS all four actual intrinsic streams, three retained-tab returns, four owned resource intervals.'}
    else{Write-Host 'Video probe: PASS, cold and warm distinct streams advanced; active decoder unknown.'}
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
