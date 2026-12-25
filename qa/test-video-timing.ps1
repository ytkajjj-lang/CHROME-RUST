param([string]$EvidenceDirectory)
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'video-timing.ps1')
function Assert-Equal([double]$Actual,[double]$Expected,[string]$Label) {
    if ([Math]::Abs($Actual-$Expected) -gt 0.00001) { throw "$Label expected $Expected, got $Actual" }
}
function Assert-Rejected([scriptblock]$Action,[string]$Label) {
    $rejected=$false
    try { & $Action | Out-Null } catch { $rejected=$true }
    if (!$rejected) { throw "Expected rejection: $Label" }
}
$start='2026-12-25T17:27:31.862890+00:00'
$frame='2026-12-25T17:27:32.003493+00:00'
Assert-Equal (Get-VideoElapsedMilliseconds $frame $start) 140.6 'ISO string fractions'
$typedStart=Convert-VideoTimestampUtc $start
$typedFrame=Convert-VideoTimestampUtc $frame
Assert-Equal (Get-VideoElapsedMilliseconds $typedFrame $typedStart) 140.6 'typed DateTime fractions'
$offsetFrame=[DateTimeOffset]::Parse('2026-12-25T19:27:32.003493+02:00',[Globalization.CultureInfo]::InvariantCulture)
Assert-Equal (Get-VideoElapsedMilliseconds $offsetFrame $typedStart) 140.6 'typed DateTimeOffset with offset'
$typedJson=('{"time_utc":"'+$frame+'"}'|ConvertFrom-Json).time_utc
Assert-Equal (Get-VideoElapsedMilliseconds $typedJson $typedStart) 140.6 'default ConvertFrom-Json conversion'
Assert-Equal (Get-VideoElapsedMilliseconds '2026-12-25T17:27:31.862900Z' $start) 0.0 'non-negative tiny fraction rounds to 0'
Assert-Rejected { Get-VideoElapsedMilliseconds '2026-12-25T17:27:31.862889Z' $start } 'negative before rounding'
Assert-Rejected { Get-VideoElapsedMilliseconds '2026-12-25T17:31:32.003493Z' $start } 'unreasonable observation'
Assert-Rejected { Get-VideoElapsedMilliseconds '2026-12-25T17:27:32.003493' $start } 'missing timezone'
Assert-Rejected { Get-VideoElapsedMilliseconds ([DateTime]::SpecifyKind($typedFrame,[DateTimeKind]::Unspecified)) $typedStart } 'ambiguous typed timestamp'
Write-Host 'PASS fractional ISO, typed DateTime/DateTimeOffset/JSON and rejected invalid elapsed times'
if (!$EvidenceDirectory) { return }
# Optional offline replay of already-downloaded *evidence-only* ZIPs from the
# exact native run; no binary bundle, browser launch or external network access.
$inputs=@(
    @{arch='x64';archive='x64-evidence.zip';sha='383294f4e56d952c7891f1e18c98e5ebe8c66a26ee5d1f8e85c278ec0c2bbcbc';entry='ChromeRust-QA-Video-841c71107bf24c77884ec2098490ec0d/requests.jsonl';expected=@(140.6,61.0)},
    @{arch='x86';archive='x86-evidence.zip';sha='1a3effc2f21a8a8d567836e386592233293ca99e60f5accc500fdae05684bd49';entry='ChromeRust-QA-Video-143fb4c3ac4f44118d3c538b1b49db6b/requests.jsonl';expected=@(108.1,68.0)}
)
foreach ($inputData in $inputs) {
    $path=Join-Path $EvidenceDirectory $inputData.archive
    if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $inputData.sha) { throw 'Unexpected evidence ZIP digest.' }
    $zip=[IO.Compression.ZipFile]::OpenRead($path)
    try {
        $entry=$zip.GetEntry($inputData.entry)
        if (!$entry -or $entry.Length -gt 100000) { throw 'Unexpected evidence entry.' }
        $reader=[IO.StreamReader]::new($entry.Open())
        try { $lines=$reader.ReadToEnd() -split "\r?\n" } finally { $reader.Dispose() }
    } finally { $zip.Dispose() }
    $typed=@($lines|Where-Object {$_}|ForEach-Object {$_|ConvertFrom-Json -ErrorAction Stop})
    # -DateKind was added in pwsh 7.5. Older versions can exercise the native
    # default string path; the synthetic typed cases above still cover both.
    if ((Get-Command ConvertFrom-Json).Parameters.ContainsKey('DateKind')) {
        $strings=@($lines|Where-Object {$_}|ForEach-Object {$_|ConvertFrom-Json -DateKind String -ErrorAction Stop})
    } else { $strings=$typed }
    for ($i=0;$i -lt 2;$i++) {
        $stream=@('a','b')[$i]
        foreach ($form in @(@{name='default';rows=$typed},@{name='string';rows=$strings})) {
            $page=@($form.rows|Where-Object {$_.route -eq "/video-proof/$stream" -and $_.method -eq 'GET' -and $_.status -eq 200 -and $_.phase -eq 'start'}|Select-Object -First 1)
            $first=@($form.rows|Where-Object {$_.route -eq "/video-proof-event/$stream" -and $_.event -eq 'frame' -and !$_.paused -and !$_.hidden -and $_.width -eq 1280 -and $_.height -eq 720}|Sort-Object sequence|Select-Object -First 1)
            if ($page.Count -ne 1 -or $first.Count -ne 1) { throw 'Missing actual raw receipt.' }
            $elapsed=Get-VideoElapsedMilliseconds $first[0].time_utc $page[0].time_utc
            Assert-Equal $elapsed $inputData.expected[$i] "$($inputData.arch)/$stream/$($form.name)"
            Write-Host "PASS $($inputData.arch)/$stream/$($form.name) page-request-start to first observed frame receipt: $elapsed ms"
        }
    }
}
Write-Host 'Offline raw receipt replay PASS; native timing script has not been rerun.'
