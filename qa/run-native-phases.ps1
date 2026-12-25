param(
    [Parameter(Mandatory=$true)][string]$Exe,
    [ValidateSet('x64','x86')][string]$Architecture
)
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Independent native phase runner requires disposable hosted Windows CI.'
}
$smoke=Join-Path $PSScriptRoot 'smoke-windows.ps1'
$video=Join-Path $PSScriptRoot 'video-probe.ps1'
$phases=@(
    @{name='extended-download-session';flags=@{Extended=$true;Downloads=$true;SessionRestart=$true}},
    @{name='media';flags=@{Media=$true}},
    @{name='history';flags=@{History=$true}},
    @{name='settings';flags=@{Settings=$true}},
    @{name='security';flags=@{Security=$true}},
    @{name='long-page';flags=@{LongPage=$true}},
    @{name='privacy';flags=@{Privacy=$true}},
    @{name='required-vp9';flags=@{}},
    @{name='required-video-matrix';flags=@{}}
)
$results=[Collections.Generic.List[object]]::new()
foreach ($phase in $phases) {
    $label=$phase.name
    try {
        # Every script validates the package and creates fresh isolated profiles.
        # A previous failure must not hide another independent scenario.
        if ($label -eq 'required-vp9') {
            & $video -Exe $Exe
        } elseif ($label -eq 'required-video-matrix') {
            & $video -Exe $Exe -Matrix
        } else {
            $flags=$phase.flags
            & $smoke -Exe $Exe -Architecture $Architecture -StartupSeconds 120 @flags
        }
        $results.Add([pscustomobject]@{phase=$label;result='PASS'})
    } catch {
        # The child emits its precise isolated evidence. Do not mask failures.
        $results.Add([pscustomobject]@{phase=$label;result='FAIL';error=$_.Exception.Message})
        Write-Host "Native phase FAIL: $label ($($_.Exception.Message))"
    }
}
$failed=@($results | Where-Object result -ne 'PASS')
[pscustomobject]@{architecture=$Architecture;status=$(if($failed.Count){'FAIL'}else{'PASS'});phases=$results.ToArray()} |
    ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $env:TEMP 'native-phase-summary.json') -Encoding utf8
if ($failed.Count) { throw "Required native phases failed: $($failed.phase -join ', ')" }
Write-Host 'All independent required native phases passed.'
