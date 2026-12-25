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
