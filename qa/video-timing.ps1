# Video observation timestamps must preserve sub-second precision. In pwsh
# 7.5+, ConvertFrom-Json may already return a typed DateTime. Calling Parse
# on that object coerces through localized text, which can discard fractions.
function Convert-VideoTimestampUtc([object]$Value) {
    if ($Value -is [DateTimeOffset]) { return $Value.UtcDateTime }
    if ($Value -is [DateTime]) {
        if ($Value.Kind -eq [DateTimeKind]::Unspecified) { throw 'Video timing timestamp lacks an explicit timezone.' }
        return $Value.ToUniversalTime()
    }
    if ($Value -isnot [string] -or $Value -notmatch '^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d{1,7})?(?:Z|[+-]\d{2}:\d{2})$') {
        throw 'Video timing timestamp is not an explicit ISO-8601 instant.'
    }
    $parsed=[DateTimeOffset]::MinValue
    if (![DateTimeOffset]::TryParse($Value,[Globalization.CultureInfo]::InvariantCulture,
        [Globalization.DateTimeStyles]::None,[ref]$parsed)) {
        throw 'Video timing timestamp cannot be parsed.'
    }
    return $parsed.UtcDateTime
}
function Get-VideoElapsedMilliseconds([object]$Timestamp,[object]$PhaseStart,[double]$MaxReasonableMilliseconds=200000) {
    if ([double]::IsNaN($MaxReasonableMilliseconds) -or [double]::IsInfinity($MaxReasonableMilliseconds) -or
        $MaxReasonableMilliseconds -le 0 -or $MaxReasonableMilliseconds -gt 600000) {
        throw 'Invalid video timing bound.'
    }
    $eventUtc=Convert-VideoTimestampUtc $Timestamp
    $phaseUtc=Convert-VideoTimestampUtc $PhaseStart
    $elapsed=($eventUtc-$phaseUtc).TotalMilliseconds
    # Reject inaccurate/out-of-order observations instead of silently clamping
    # negative values to zero. This is separate from the actual playback gate.
    if ($elapsed -lt 0 -or $elapsed -gt $MaxReasonableMilliseconds) {
        throw 'Video timing observation is negative or outside the bounded phase.'
    }
    return [Math]::Round($elapsed,1)
}

# Shared actual owned process-tree counters for PCM and the video matrix.
function Get-OwnedResourceSnapshot([System.Diagnostics.Process]$Browser, [DateTime]$OwnerStarted, [string]$Phase) {
    $owner=[uint32]$Browser.Id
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
    return $snapshot
}

function Get-OwnedCPUInterval([string]$Phase, $Begin, $End) {
    # Deliberately measure only identities present in both snapshots; never claim
    # CPU from a process that started or exited between the endpoints.
    $elapsed = ((Convert-VideoTimestampUtc $End.end_utc) - (Convert-VideoTimestampUtc $Begin.end_utc)).TotalSeconds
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
    return [pscustomobject]@{
        phase=$Phase; interval_seconds=[Math]::Round($elapsed,3)
        matched_processes=$matched; newly_seen_at_end=$newCount
        missing_at_end=$Begin.process_count-$matched
        matched_cpu_seconds=[Math]::Round($cpuSeconds,4)
        one_core_percent=[Math]::Round(100*$cpuSeconds/$elapsed,2)
        logical_processors=[Environment]::ProcessorCount
        limitation='Matching PID and creation time only; CPU of transient or unmatched processes excluded. One-core percent may exceed 100.'
    }
}

# Require a genuine known CEF decoder on this architecture, not merely four
# syntactically valid UNKNOWN/fallback dialogs. The owned C# parser already
# validates exact known enum names and only classifies one matching player as
# OBSERVED. Unknown individual streams remain honestly reported NOT_PROVEN.
function Get-VideoDecoderGate($Observations) {
    $required=@('vp9-1080p','vp9-2160p','av1-1080p','av1-2160p')
    $seen=[Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $known=[Collections.Generic.List[string]]::new()
    foreach($observation in $Observations){
        if($observation.stream -cnotin $required -or !$seen.Add([string]$observation.stream)) { throw 'Duplicate or unexpected matrix decoder observation.' }
        if($observation.status -ceq 'OBSERVED'){
            if($observation.player_count -ne 1 -or [string]::IsNullOrWhiteSpace($observation.decoder) -or $observation.decoder -in @('unknown','неизвестно')) { throw 'OBSERVED decoder must name an actual unambiguous CEF player.' }
            $known.Add([string]$observation.stream)
        }elseif($observation.status -cne 'NOT_PROVEN'){throw 'Unexpected decoder observation status.'}
    }
    if($seen.Count -ne $required.Count){throw 'Missing mandatory video diagnostic observation.'}
    return [pscustomobject]@{
        status=$(if($known.Count -gt 0){'PASS'}else{'FAIL'}); required_known_observations=1; observed_count=$known.Count;
        not_proven_count=($required.Count-$known.Count); observed_streams=$known.ToArray(); vp9_observed=(@($known|Where-Object {$_ -like 'vp9-*'}).Count -gt 0);
        limitation='Actual CEF decoder name for the exact local player, not physical hardware acceleration.'
    }
}
