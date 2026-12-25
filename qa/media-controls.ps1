param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [int]$TimeoutSeconds = 90
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Media smoke requires Windows.' }
if ($TimeoutSeconds -lt 10 -or $TimeoutSeconds -gt 90) { throw 'Invalid timeout.' }
$base = [string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$') { throw 'Only the isolated local fixture is allowed.' }
$media = $Manifest.media_proof
if (!$media -or $media.page_url -ne ($base + '/media-proof') -or
    $media.title -ne 'Fixture One' -or $media.button -ne 'Start fixture audio' -or
    $media.duration_seconds -ne 240 -or $media.event_route -ne '/media-proof-event') {
    throw 'Unexpected media fixture manifest.'
}
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
if (-not ('ChromeRustQaMediaWindow' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'MediaWin32.cs') }
$Browser.Refresh()
if ($Browser.HasExited -or $Browser.MainWindowHandle -eq 0) { throw 'No browser host window.' }
$owner = [uint32]$Browser.Id
$ownerStarted = $Browser.StartTime.ToUniversalTime()
$root = [IntPtr]$Browser.MainWindowHandle
[ChromeRustQaWin32]::ValidateRoot($root, $owner)
$resultFile = Join-Path $QaDirectory 'media-controls.json'
$steps = New-Object System.Collections.Generic.List[object]
$snapshots = New-Object System.Collections.Generic.List[object]
$cpuIntervals = New-Object System.Collections.Generic.List[object]
$captureReports = New-Object System.Collections.Generic.List[object]
$gpuReports = New-Object System.Collections.Generic.List[object]
$step = 'setup'
$pageId = $null

function Wait-Until([string]$Label, [scriptblock]$Predicate) {
    $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $Browser.Refresh()
        if ($Browser.HasExited) { throw "Browser unexpectedly exited during $Label" }
        if (& $Predicate) { return }
        Start-Sleep -Milliseconds 150
    }
    throw "Timeout waiting for $Label"
}
function Get-Rows {
    if (!(Test-Path -LiteralPath $RequestLog)) { return @() }
    try {
        return @(Get-Content -LiteralPath $RequestLog -ErrorAction Stop | ForEach-Object {
            try { $_ | ConvertFrom-Json -ErrorAction Stop } catch {}
        })
    } catch { return @() }
}
function Get-MediaRows {
    return @(Get-Rows | Where-Object { $_.route -eq '/media-proof-event' -and $_.page_id -eq $pageId } |
        Sort-Object -Property sequence)
}
function Latest-Media {
    $rows = @(Get-MediaRows)
    if (!$rows) { return $null }
    return $rows[-1]
}
function Assert-MediaPage {
    $all = @(Get-Rows | Where-Object { $_.route -eq '/media-proof-event' -and $_.page_id })
    $ids = @($all | Select-Object -ExpandProperty page_id -Unique)
    if ($ids.Count -ne 1 -or $ids[0] -ne $pageId) { throw 'Playback page was recreated or missing.' }
    if (@($all | Where-Object { $_.event -in @('error','ended','seeking','pause') }).Count -gt 0) {
        throw 'Unexpected media error, end, seek, or pause.'
    }
}
function Address-Is([string]$Url) { return [ChromeRustQaWin32]::Address($root,$owner) -eq $Url }
function Download-Completed {
    return @(Get-Rows | Where-Object { $_.route -eq '/media-long-download' -and $_.method -eq 'GET' -and
        $_.completed -eq $true -and $_.status -eq 200 }).Count -gt 0
}
function Download-Started {
    return @(Get-Rows | Where-Object { $_.route -eq '/media-long-download' -and $_.method -eq 'GET' -and
        $_.status -eq 200 -and $_.bytes_planned -eq 33554432 }).Count -gt 0
}
function Verified-Download {
    $def = $Manifest.downloads.PSObject.Properties['/media-long-download'].Value
    if (!$def -or $def.filename -ne 'fixture-media-32m.bin' -or $def.bytes -ne 33554432 -or
        $def.sha256 -notmatch '^[0-9a-f]{64}$') { throw 'Unexpected download manifest.' }
    $folders = @(Get-ChildItem -LiteralPath $DownloadDirectory -Directory | Where-Object {
        $_.Name -match ('^chrome-' + [regex]::Escape([string]$owner) + '-[0-9]+-[0-9]+$') -and
        -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
    })
    $matches = @($folders | ForEach-Object {
        $file = Join-Path $_.FullName $def.filename
        if (Test-Path -LiteralPath $file -PathType Leaf) {
            $f = Get-Item -LiteralPath $file
            if (-not ($f.Attributes -band [IO.FileAttributes]::ReparsePoint)) { $f }
        }
    })
    if ($matches.Count -gt 1) { throw 'Ambiguous fixture download files.' }
    if ($matches.Count -ne 1 -or $matches[0].Length -ne $def.bytes) { return $false }
    try { return (Get-FileHash -LiteralPath $matches[0].FullName -Algorithm SHA256).Hash -eq $def.sha256 }
    catch { return $false }
}
function Resource-Snapshot([string]$Phase) {
    # Query only direct descendants of already validated, live process IDs.
    # Creation timestamps reject a recycled PID/parent relationship. No command lines.
    $start = [DateTime]::UtcNow
    $Browser.Refresh()
    if ($Browser.HasExited -or $Browser.StartTime.ToUniversalTime() -ne $ownerStarted) {
        throw 'QA browser PID changed while measuring.'
    }
    $pending = New-Object 'System.Collections.Generic.Queue[object]'
    $pending.Enqueue([pscustomobject]@{ id=$owner; parent=[uint32]0; started=$ownerStarted })
    $seen = New-Object 'System.Collections.Generic.HashSet[uint32]'
    $rows = New-Object 'System.Collections.Generic.List[object]'
    $exited = 0
    $enumerationErrors = 0
    while ($pending.Count -gt 0) {
        $item = $pending.Dequeue()
        if (!$seen.Add([uint32]$item.id)) { continue }
        if ($seen.Count -gt 256) { throw 'Unexpectedly large fixture browser process tree.' }
        $p = $null
        try {
            $p = Get-Process -Id $item.id -ErrorAction Stop
            $started = $p.StartTime.ToUniversalTime()
            if ($started -ne $item.started) { $exited++; continue }
            $rows.Add([pscustomobject]@{ pid=[uint32]$p.Id; parent_pid=[uint32]$item.parent;
                started_utc=$started.ToString('o'); cpu_ticks=[int64]$p.TotalProcessorTime.Ticks;
                private_bytes=[int64]$p.PrivateMemorySize64; working_set_bytes=[int64]$p.WorkingSet64 })
            try {
                $children = @(Get-CimInstance -ClassName Win32_Process -Filter ("ParentProcessId = " + [uint32]$item.id) -Property ProcessId,ParentProcessId,CreationDate -ErrorAction Stop)
            } catch {
                $enumerationErrors++
                continue
            }
            # If the parent exited during WMI query, don't walk its stale PID.
            $p.Refresh()
            if ($p.HasExited -or $p.StartTime.ToUniversalTime() -ne $started) { $exited++; continue }
            foreach ($child in $children) {
                if ([uint32]$child.ParentProcessId -ne [uint32]$item.id -or !$child.CreationDate) { continue }
                try {
                    $cp = Get-Process -Id ([uint32]$child.ProcessId) -ErrorAction Stop
                    $cs = $cp.StartTime.ToUniversalTime()
                    $cp.Dispose()
                    $wmiTime = ([DateTime]$child.CreationDate).ToUniversalTime()
                    # CIM creation timestamp rounds to microseconds, not .NET ticks.
                    if ($cs -lt $started -or [Math]::Abs(($cs-$wmiTime).TotalMilliseconds) -gt 5) { $exited++; continue }
                    $pending.Enqueue([pscustomobject]@{ id=[uint32]$child.ProcessId; parent=[uint32]$item.id; started=$cs })
                } catch { $exited++ }
            }
        } catch { $exited++ }
        finally { if ($p) { $p.Dispose() } }
    }
    if (@($rows | Where-Object { $_.pid -eq $owner }).Count -ne 1) { throw 'Root metrics missing.' }
    if ($enumerationErrors -gt 0 -or $rows.Count -lt 2) {
        throw 'CEF process-tree metrics incomplete: expected root plus renderer descendants, with no WMI enumeration error.'
    }
    $snapshot = [pscustomobject]@{ phase=$Phase; start_utc=$start.ToString('o');
        end_utc=[DateTime]::UtcNow.ToString('o'); process_count=$rows.Count; exited_or_unreadable=$exited;
        private_bytes=[int64](($rows | Measure-Object -Property private_bytes -Sum).Sum);
        working_set_bytes=[int64](($rows | Measure-Object -Property working_set_bytes -Sum).Sum);
        processes=$rows.ToArray() }
    $snapshots.Add($snapshot)
    Write-Host "Media snapshot $Phase : $($snapshot.process_count) processes; private=$($snapshot.private_bytes), working_set=$($snapshot.working_set_bytes)"
}
function Record-Pass([string]$Name,[object]$Details) {
    $steps.Add([pscustomobject]@{ test=$Name; result='PASS'; details=$Details })
    Write-Host "Media: PASS $Name"
}
function Add-GpuObservation([string]$Phase,$Snapshot) {
    # Diagnostic only, in hosted CI. Query command-line type only after exact
    # creation-time/parent validation; retain neither raw commands nor LUIDs.
    # No GPU class/data is a valid UNAVAILABLE result, never a decode PASS.
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        $gpuReports.Add([pscustomobject]@{phase=$Phase;status='SKIPPED';reason='not isolated hosted CI'})
        return
    }
    $verified=@{}
    $types=New-Object 'System.Collections.Generic.List[object]'
    $typeUnavailable=0
    foreach ($row in $Snapshot.processes) {
        try {
            $p=Get-Process -Id $row.pid -ErrorAction Stop
            $started=$p.StartTime.ToUniversalTime()
            $p.Dispose()
            if ($started.ToString('o') -ne $row.started_utc) { continue }
            $verified[[uint32]$row.pid]=$row.started_utc
            if ($row.parent_pid -eq 0) { continue }
            # Filter to this exact verified test child; never enumerate command lines.
            $process=Get-CimInstance -ClassName Win32_Process -Filter ("ProcessId = {0} AND ParentProcessId = {1}" -f $row.pid,$row.parent_pid) -Property ProcessId,ParentProcessId,CreationDate,CommandLine -OperationTimeoutSec 3 -ErrorAction Stop
            if (!$process -or [Math]::Abs((([DateTime]$process.CreationDate).ToUniversalTime()-$started).TotalMilliseconds) -gt 5) { $typeUnavailable++;continue }
            $kind='other'
            if ([string]$process.CommandLine -match '(?:^|\s)--type=(gpu-process|renderer|utility)(?:\s|$)') { $kind=$Matches[1] }
            $types.Add([pscustomobject]@{pid=[uint32]$row.pid;type=$kind})
        } catch { $typeUnavailable++ }
    }
    $counters=New-Object 'System.Collections.Generic.List[object]'
    $counterStatus='UNAVAILABLE'
    if ($verified.Count -gt 0) {
        try {
            # Filter by already validated PIDs in WMI before reading counter data.
            $filter=(@($verified.Keys | ForEach-Object {"Name LIKE 'pid[_]${_}[_]%'"}) -join ' OR ')
            $instances=@(Get-CimInstance -ClassName Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -Filter $filter -Property Name,UtilizationPercentage -OperationTimeoutSec 3 -ErrorAction Stop)
            foreach ($instance in $instances) {
                if ([string]$instance.Name -notmatch '^pid_([0-9]+)_.+_engtype_(3D|VideoDecode)$') { continue }
                $counterPid=[uint32]$Matches[1];$engineType=$Matches[2]
                if (!$verified.ContainsKey($counterPid)) { continue }
                $p=Get-Process -Id $counterPid -ErrorAction SilentlyContinue
                if (!$p) { continue }
                try { if ($p.StartTime.ToUniversalTime().ToString('o') -ne $verified[$counterPid]) { continue } }
                finally { $p.Dispose() }
                $counters.Add([pscustomobject]@{pid=$counterPid;engine_type=$engineType;utilization_percent=[double]$instance.UtilizationPercentage})
            }
            if ($counters.Count -gt 0) { $counterStatus='OBSERVED' }
        } catch { $counterStatus='UNAVAILABLE' }
    }
    $gpuReports.Add([pscustomobject]@{phase=$Phase;status=$counterStatus;
        owned_gpu_process_observed=(@($types|Where-Object {$_.type -eq 'gpu-process'}).Count -gt 0);
        owned_process_types=$types.ToArray();unavailable_process_types=$typeUnavailable;
        owned_gpu_engine_samples=$counters.ToArray();
        limitation='Presence of CEF GPU process/counters alone does not demonstrate hardware acceleration or video decode. Fixture is PCM, not video.'})
}
function Add-CPUInterval([string]$Phase, $Begin, $End) {
    # Deliberately measure only identities present in both snapshots; never claim
    # CPU from a process that started or exited between the endpoints.
    $elapsed = ([DateTime]::Parse($End.end_utc).ToUniversalTime() - [DateTime]::Parse($Begin.end_utc).ToUniversalTime()).TotalSeconds
    if ($elapsed -le 0) { throw 'Invalid CPU sample interval.' }
    $byIdentity = @{}
    foreach ($row in $Begin.processes) { $byIdentity["$($row.pid)/$($row.started_utc)"] = $row }
    $matched = 0; $cpuTicks = [int64]0; $newCount = 0
    foreach ($row in $End.processes) {
        $key = "$($row.pid)/$($row.started_utc)"
        if (!$byIdentity.ContainsKey($key)) { $newCount++; continue }
        $delta = [int64]$row.cpu_ticks - [int64]$byIdentity[$key].cpu_ticks
        if ($delta -lt 0) { throw 'Owned CPU counter regressed.' }
        $cpuTicks += $delta; $matched++
    }
    if ($matched -lt 1) { throw 'No stable test-process CPU identities.' }
    $cpuSeconds = $cpuTicks / [TimeSpan]::TicksPerSecond
    $cpuIntervals.Add([pscustomobject]@{
        phase=$Phase; interval_seconds=[Math]::Round($elapsed,3)
        matched_processes=$matched; newly_seen_at_end=$newCount
        missing_at_end=$Begin.process_count-$matched
        matched_cpu_seconds=[Math]::Round($cpuSeconds,4)
        one_core_percent=[Math]::Round(100*$cpuSeconds/$elapsed,2)
        logical_processors=[Environment]::ProcessorCount
        limitation='Matching PID and creation time only; CPU of transient or unmatched processes excluded. One-core percent may exceed 100.'
    })
}
function Capture-Optional([string]$Phase, [string]$Url) {
    # Capture only the explicitly owned HWND in disposable CI, never desktop or
    # other windows. A hung/blank native PrintWindow is evidence unavailable,
    # not a reason to use global screenshot capture.
    if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
        $captureReports.Add([pscustomobject]@{phase=$Phase;status='SKIPPED';reason='not isolated hosted CI'})
        return
    }
    if (!(Address-Is $Url) -or [ChromeRustQaMediaWindow]::Iconic($root,$owner)) { throw 'Incorrect fixture capture state.' }
    $winPS = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
    $helper = Join-Path $PSScriptRoot 'CaptureOwnedWindow.ps1'
    $output = Join-Path $QaDirectory ("native-window-$Phase.png")
    $capture = Start-Process -FilePath $winPS -ArgumentList @('-NoProfile','-NonInteractive','-STA','-File',('"' + $helper + '"'),'-RootHandle',([string]$root.ToInt64()),'-OwnerPid',([string]$owner),'-StartedUtc',($ownerStarted.ToString('o')),'-OutputPath',('"' + $output + '"')) -PassThru
    try {
        $ok = $capture.WaitForExit(15000)
        if (!$ok) { Stop-Process -Id $capture.Id -Force -ErrorAction SilentlyContinue }
        $status = if ($ok -and $capture.ExitCode -eq 0 -and (Test-Path -LiteralPath $output -PathType Leaf)) {'CAPTURED'} else {'UNAVAILABLE'}
        $captureReports.Add([pscustomobject]@{phase=$Phase;status=$status;file=(Split-Path -Leaf $output);limitation='Only owned HWND PrintWindow; native compositor may omit CEF pixels.'})
        Write-Host "Media native capture $Phase : $status"
    } finally { $capture.Dispose() }
}
function Wait-Advance([string]$Name, [scriptblock]$NativeState, [string]$ResourcePhase, [bool]$MustOverlapDownload = $false, [double]$MinimumAdvance = 25.0) {
    # Establish baseline *inside* the verified native phase. Require continuous
    # native-state checks and reject completed download before elapsed proof.
    $phaseStart = [DateTime]::UtcNow
    Wait-Until "$Name initial in-phase sample" {
        Assert-MediaPage
        if (!(& $NativeState)) { return $false }
        $first = Latest-Media
        if (!$first -or $first.paused -or [DateTime]::Parse($first.time_utc).ToUniversalTime() -lt $phaseStart) { return $false }
        if ($MustOverlapDownload -and (Download-Completed)) { throw 'Download completed before in-phase media sample.' }
        return $true
    }
    $baseline = Latest-Media
    Resource-Snapshot "$ResourcePhase-begin"
    $begin = $snapshots[$snapshots.Count-1]
    Wait-Until $Name {
        Assert-MediaPage
        if (!(& $NativeState)) { throw 'Native phase state changed before timeline proof.' }
        if ($MustOverlapDownload -and (Download-Completed)) { throw 'Download completed before full overlap proof.' }
        $latest = Latest-Media
        if (!$latest -or $latest.paused -or $latest.seconds -lt ($baseline.seconds + $MinimumAdvance)) { return $false }
        if ([DateTime]::Parse($latest.time_utc).ToUniversalTime() -lt $phaseStart) { return $false }
        return $true
    }
    $last = Latest-Media
    Resource-Snapshot "$ResourcePhase-end"
    $finish = $snapshots[$snapshots.Count-1]
    if (!(& $NativeState) -or ($MustOverlapDownload -and (Download-Completed))) { throw 'Phase ended before final owned resource snapshot.' }
    Add-CPUInterval $ResourcePhase $begin $finish
    $buffering = @(Get-MediaRows | Where-Object { $_.event -in @('waiting','stalled') -and $_.sequence -ge $baseline.sequence -and $_.sequence -le $last.sequence }).Count
    Record-Pass $Name ([pscustomobject]@{
        page_id=$pageId; baseline_seconds=$baseline.seconds; final_seconds=$last.seconds;
        minimum_advance_seconds=$MinimumAdvance
        elapsed_wall_seconds=[Math]::Round(([DateTime]::UtcNow-$phaseStart).TotalSeconds,2);
        page_hidden=$last.hidden; buffering_events=$buffering;
        native_condition_verified=$true; download_in_progress=$MustOverlapDownload
    })
}

try {
    $step = 'idle-one resource baseline'
    Wait-Until $step { (Address-Is ($base+'/one')) -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One') -eq 1 -and [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 2 }
    Resource-Snapshot 'idle-one-begin'
    $idleBegin = $snapshots[$snapshots.Count-1]
    Start-Sleep -Seconds 5
    Resource-Snapshot 'idle-one-end'
    Add-CPUInterval 'idle-one' $idleBegin $snapshots[$snapshots.Count-1]
    Capture-Optional 'one' ($base+'/one')
    Add-GpuObservation 'idle-one' $snapshots[$snapshots.Count-1]
    Record-Pass $step $null

    $step = 'media page trusted native Play'
    [ChromeRustQaWin32]::Navigate($root,$owner,$media.page_url)
    Wait-Until $step {
        $ready = @(Get-Rows | Where-Object { $_.route -eq '/media-proof-event' -and $_.event -eq 'ready' })
        return (Address-Is $media.page_url) -and $ready.Count -eq 1
    }
    $pageId = @(Get-Rows | Where-Object { $_.route -eq '/media-proof-event' -and $_.event -eq 'ready' })[0].page_id
    if ((Latest-Media).paused -ne $true) { throw 'Unexpected autoplay before trusted gesture.' }
    $winPS = Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
    $helperPath = Join-Path $PSScriptRoot 'InvokeMediaPlay.ps1'
    $invoke = Start-Process -FilePath $winPS -ArgumentList @('-NoProfile','-NonInteractive','-STA','-File',('"' + $helperPath + '"'),'-RootHandle',([string]($root.ToInt64())),'-OwnerPid',([string]$owner)) -PassThru
    try {
        if (!$invoke.WaitForExit(25000)) { Stop-Process -Id $invoke.Id -Force -ErrorAction SilentlyContinue; throw 'Owned media UIA helper timed out.' }
        if ($invoke.ExitCode -ne 0) { throw "Owned media UIA failed: $($invoke.ExitCode)" }
    } finally { $invoke.Dispose() }
    Wait-Until $step {
        Assert-MediaPage
        $gestures = @(Get-MediaRows | Where-Object { $_.event -eq 'gesture' -and $_.trusted -and $_.activated })
        $playing = @(Get-MediaRows | Where-Object { $_.event -eq 'playing' -and !$_.paused })
        return $gestures.Count -eq 1 -and $playing.Count -ge 1 -and (Latest-Media).seconds -ge 2
    }
    Record-Pass $step ([pscustomobject]@{page_id=$pageId; trusted=$true; activated=$true; seconds=(Latest-Media).seconds})
    Capture-Optional 'media' $media.page_url
    Wait-Advance 'foreground playback baseline' { Address-Is $media.page_url } 'media-playing-foreground' $false 5
    Add-GpuObservation 'media-playing-foreground' $snapshots[$snapshots.Count-1]

    $step = 'media advances while other tab active'
    [ChromeRustQaWin32]::ClickStatic($root,$owner,15)
    Wait-Until 'second tab created' { [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 4 }
    [ChromeRustQaWin32]::Navigate($root,$owner,($base+'/two'))
    Wait-Until 'second tab active' { (Address-Is ($base+'/two')) -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture Two') -eq 1 }
    Wait-Advance $step { Address-Is ($base+'/two') } 'media-playing-background-tab'
    Add-GpuObservation 'media-playing-background-tab' $snapshots[$snapshots.Count-1]

    $step = 'media advances while download in progress'
    if ((Download-Started) -or (Verified-Download)) { throw 'Fixture download already started.' }
    [ChromeRustQaWin32]::Navigate($root,$owner,($base+'/media-long-download'))
    Wait-Until 'paced download starts' { (Download-Started) -and !(Download-Completed) }
    Wait-Advance $step { !(Address-Is $media.page_url) } 'media-playing-background-download' $true
    Wait-Until 'paced download file verified' { (Download-Completed) -and (Verified-Download) }
    Record-Pass 'download SHA256' ([pscustomobject]@{verified=$true; bytes=33554432})

    $step = 'media advances while host minimized'
    [ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture One')
    Wait-Until 'media tab foreground' { Address-Is $media.page_url }
    [ChromeRustQaMediaWindow]::Minimize($root,$owner)
    try {
        Wait-Until 'native host minimized' { [ChromeRustQaMediaWindow]::Iconic($root,$owner) }
        Wait-Advance $step { [ChromeRustQaMediaWindow]::Iconic($root,$owner) } 'media-playing-minimized'
        if (![ChromeRustQaMediaWindow]::Iconic($root,$owner)) { throw 'Host restored before screenshot-free metric snapshot.' }
    } finally { [ChromeRustQaMediaWindow]::Restore($root,$owner) }
    Wait-Until 'host restored' { ![ChromeRustQaMediaWindow]::Iconic($root,$owner) }
    Assert-MediaPage

    $step = 'restore original one-tab smoke state'
    [ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture Two')
    [ChromeRustQaWin32]::CloseFixtureTab($root,$owner,'Fixture Two')
    Wait-Until 'second tab closed' { [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 2 -and (Address-Is $media.page_url) }
    # The address edit exposes a pending URL immediately. Do not close the
    # browser until the genuine new HTTP response and renderer JS have arrived
    # and the app's normal asynchronous session writer has saved the commit.
    $oneBefore = @(Get-Rows | Where-Object { $_.route -eq '/one' -and $_.method -eq 'GET' -and $_.status -eq 200 -and $_.completed -eq $true }).Count
    $readyBefore = @(Get-Rows | Where-Object { $_.route -eq '/render-ready' -and $_.method -eq 'GET' -and $_.status -eq 204 -and $_.completed -eq $true }).Count
    [ChromeRustQaWin32]::Navigate($root,$owner,($base+'/one'))
    Wait-Until 'new fixture page and renderer commit' {
        $oneAfter = @(Get-Rows | Where-Object { $_.route -eq '/one' -and $_.method -eq 'GET' -and $_.status -eq 200 -and $_.completed -eq $true }).Count
        $readyAfter = @(Get-Rows | Where-Object { $_.route -eq '/render-ready' -and $_.method -eq 'GET' -and $_.status -eq 204 -and $_.completed -eq $true }).Count
        (Address-Is ($base+'/one')) -and $oneAfter -gt $oneBefore -and $readyAfter -gt $readyBefore -and [ChromeRustQaWin32]::DynamicButtonCount($root,$owner) -eq 2
    }
    $sessionPath = Join-Path $QaDirectory 'profile/session.json'
    Wait-Until 'normal autosave of committed one-tab fixture' {
        try {
            $saved = Get-Content -LiteralPath $sessionPath -Raw -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop
            $tabs = @($saved.tabs)
            $tabs.Count -eq 1 -and $saved.active -eq 0 -and $tabs[0].url -eq ($base+'/one')
        } catch { $false }
    }
    Record-Pass $step @{ new_http_and_renderer_callback=$true; committed_session_autosave=$true }

    [pscustomobject]@{ status='PASS'; steps=$steps.ToArray(); resource_snapshots=$snapshots.ToArray(); cpu_intervals=$cpuIntervals.ToArray(); capture_reports=$captureReports.ToArray(); gpu_observations=$gpuReports.ToArray();
        limitation='Trusted local PCM HTMLMediaElement timeline advanced. Not hardware audio capture, YouTube, FPS, or measured resource savings. Memory samples sum only owned process private/working-set counters; shared pages can be counted more than once.' } |
        ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $resultFile -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{ test=$step; result='FAIL'; error=$_.Exception.Message })
    [pscustomobject]@{ status='FAIL'; steps=$steps.ToArray(); resource_snapshots=$snapshots.ToArray(); cpu_intervals=$cpuIntervals.ToArray(); capture_reports=$captureReports.ToArray(); gpu_observations=$gpuReports.ToArray(); limitation='No autoplay override, DOM injection, or global input fallback.' } |
        ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $resultFile -Encoding utf8
    throw
}
