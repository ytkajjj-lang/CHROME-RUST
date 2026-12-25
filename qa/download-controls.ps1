param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [int]$TimeoutSeconds = 90
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Native download smoke requires Windows.' }
$base = [string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$') { throw 'Fixture must be loopback.' }
$Browser.Refresh()
$owner = [uint32]$Browser.Id
$root = [IntPtr]$Browser.MainWindowHandle
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
[ChromeRustQaWin32]::ValidateRoot($root,$owner)
$initialAddress = [ChromeRustQaWin32]::Address($root,$owner)
if ($initialAddress -notin @(($base + '/one'), ($base + '/two'))) { throw 'Start on a known fixture page.' }
$dl = (Resolve-Path -LiteralPath $DownloadDirectory).Path
$qa = (Resolve-Path -LiteralPath $QaDirectory).Path.TrimEnd('\') + '\'
if (!$dl.StartsWith($qa,[StringComparison]::OrdinalIgnoreCase)) { throw 'Download directory must be under isolated QA root.' }
$resultPath = Join-Path $QaDirectory 'download-controls.json'
$steps = New-Object System.Collections.Generic.List[object]
$step = 'setup'
function Pass-Step([string]$Name, $Evidence) {
    $steps.Add([pscustomobject]@{ test=$Name; result='PASS'; evidence=$Evidence })
    Write-Host "Download smoke: PASS $Name"
}
function Wait-Until([string]$Label,[scriptblock]$Predicate) {
    $until = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    $last = ''
    while ([DateTime]::UtcNow -lt $until) {
        $Browser.Refresh()
        if ($Browser.HasExited) { throw "Browser exited during $Label" }
        try { if (& $Predicate) { return } } catch { $last = $_.Exception.Message }
        Start-Sleep -Milliseconds 150
    }
    throw "Timeout waiting for $Label. $last"
}
function Caption([string]$Name,[string]$State) {
    [ChromeRustQaWin32]::DownloadCaption($root,$owner,$Name,$State)
}
function Rows([string]$Route) {
    if (!(Test-Path -LiteralPath $RequestLog)) { return @() }
    @(Get-Content -LiteralPath $RequestLog | ForEach-Object {
        try { $_ | ConvertFrom-Json -ErrorAction Stop } catch {}
    } | Where-Object { $_.route -eq $Route -and $_.method -eq 'GET' })
}
function OwnedDirs {
    @(Get-ChildItem -LiteralPath $dl -Directory | Where-Object {
        $_.Name -match ('^chrome-' + [regex]::Escape([string]$owner) + '-[0-9]+-[0-9]+$') -and
        -not ($_.Attributes -band [IO.FileAttributes]::ReparsePoint)
    })
}
function Verified([string]$Route) {
    $d = $Manifest.downloads.PSObject.Properties[$Route].Value
    if (!$d -or $d.bytes -ne 16777216 -or $d.sha256 -notmatch '^[0-9a-f]{64}$' -or
       $d.filename -notin @('fixture-16m.bin','fixture-fast-16m.bin')) { throw 'Invalid fixture manifest.' }
    $matches = @(OwnedDirs | ForEach-Object {
        $p = Join-Path $_.FullName $d.filename
        if (Test-Path -LiteralPath $p -PathType Leaf) {
            $f = Get-Item -LiteralPath $p
            if ($f.Length -eq $d.bytes -and -not ($f.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                try { if ((Get-FileHash -LiteralPath $p -Algorithm SHA256).Hash -eq $d.sha256) { $f } } catch {}
            }
        }
    })
    if ($matches.Count -gt 1) { throw 'Ambiguous completed fixtures.' }
    if ($matches.Count -eq 1) { return $matches[0] }
}
try {
    $step = 'open native download panel'
    [ChromeRustQaWin32]::ClickStatic($root,$owner,19)
    [ChromeRustQaWin32]::Navigate($root,$owner,($base + '/slow-download'))
    Wait-Until $step { (Caption 'fixture-16m.bin' 'Загружается') -and @(Rows '/slow-download' | Where-Object { $_.sent_progress -ge 524288 }).Count -gt 0 }
    Pass-Step $step (Caption 'fixture-16m.bin' 'Загружается')
    $step = 'pause native and observe stable byte counter'
    Wait-Until $step { [ChromeRustQaWin32]::DownloadCommandAvailable($root,$owner,'Пауза') }
    [ChromeRustQaWin32]::DownloadCommand($root,$owner,'Пауза')
    Wait-Until $step { [bool](Caption 'fixture-16m.bin' 'Пауза') }
    # Allow buffered I/O to settle. Compare displayed received count, not network send
    # records (TCP buffering can keep server sends moving briefly during a client pause).
    Start-Sleep -Milliseconds 1000
    $paused = Caption 'fixture-16m.bin' 'Пауза'
    Start-Sleep -Milliseconds 2000
    $pausedAfter = Caption 'fixture-16m.bin' 'Пауза'
    if (!$paused -or $paused -ne $pausedAfter -or (Verified '/slow-download')) { throw 'Pause not stable or file had already completed.' }
    Pass-Step $step @{ before=$paused; after=$pausedAfter; stable_seconds=2 }
    $step = 'resume, complete and verify 16 MiB SHA256'
    Wait-Until $step { [ChromeRustQaWin32]::DownloadCommandAvailable($root,$owner,'Продолжить') }
    [ChromeRustQaWin32]::DownloadCommand($root,$owner,'Продолжить')
    Wait-Until $step { [bool](Caption 'fixture-16m.bin' 'Загружается') -or [bool](Caption 'fixture-16m.bin' 'Готово') }
    Wait-Until $step { (Caption 'fixture-16m.bin' 'Готово') -and (Verified '/slow-download') }
    $first = Verified '/slow-download'
    Pass-Step $step @{ bytes=$first.Length; sha256=(Get-FileHash -LiteralPath $first.FullName -Algorithm SHA256).Hash.ToLowerInvariant() }

    $step = 'cancel a second same-name download'
    $known = @(OwnedDirs | ForEach-Object FullName)
    [ChromeRustQaWin32]::Navigate($root,$owner,($base + '/slow-download-cancel'))
    Wait-Until $step { (Caption 'fixture-16m.bin' 'Загружается') -and @(Rows '/slow-download-cancel' | Where-Object { $_.sent_progress -ge 524288 }).Count -gt 0 }
    $new = @(OwnedDirs | Where-Object FullName -notin $known)
    if ($new.Count -ne 1) { throw 'Expected one separate reservation for same filename.' }
    Wait-Until $step { [ChromeRustQaWin32]::DownloadCommandAvailable($root,$owner,'Отмена') }
    [ChromeRustQaWin32]::DownloadCommand($root,$owner,'Отмена')
    Wait-Until $step { (Caption 'fixture-16m.bin' 'Отменена') -and @(Rows '/slow-download-cancel' | Where-Object { $_.completed -eq $false -and $_.sent -lt 16777216 }).Count -gt 0 }
    # Chromium removes its own partial data. The app removes only an empty reservation;
    # if Chromium left data, fail the cleanup test rather than delete files in QA.
    Wait-Until 'cancel reservation removed' { !(Test-Path -LiteralPath $new[0].FullName) }
    if (!(Verified '/slow-download') -or (Get-FileHash -LiteralPath $first.FullName -Algorithm SHA256).Hash -ne $Manifest.downloads.PSObject.Properties['/slow-download'].Value.sha256) {
        throw 'Prior completed download changed.'
    }
    Pass-Step $step @{ cancelled_caption=(Caption 'fixture-16m.bin' 'Отменена'); reservation_removed=$true; prior_file_preserved=$true }

    $step = 'unpaced native 16 MiB download and diagnostics'
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $Browser.Refresh()
    $cpu0 = $Browser.TotalProcessorTime.TotalSeconds
    [ChromeRustQaWin32]::Navigate($root,$owner,($base + '/large-download'))
    Wait-Until $step { (Caption 'fixture-fast-16m.bin' 'Готово') -and (Verified '/large-download') }
    $clock.Stop()
    $Browser.Refresh()
    $fast = Verified '/large-download'
    $elapsed = $clock.Elapsed.TotalSeconds
    Pass-Step $step @{
        bytes=$fast.Length; sha256=(Get-FileHash -LiteralPath $fast.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        elapsed_seconds=$elapsed; effective_mib_per_second=16/[Math]::Max($elapsed,0.001)
        host_cpu_seconds=$Browser.TotalProcessorTime.TotalSeconds-$cpu0
        note='Host CPU only, not Chromium process tree; wall time includes UI polling/hash verification, no target-PC performance claim.'
    }
    # Preserve the surrounding smoke harness's expected layout.
    [ChromeRustQaWin32]::ClickStatic($root,$owner,19)
    $step = 'restore original local page'
    $route = ([Uri]$initialAddress).AbsolutePath
    $before = @(Rows $route | Where-Object { $_.completed -eq $true }).Count
    [ChromeRustQaWin32]::Navigate($root,$owner,$initialAddress)
    Wait-Until $step { [ChromeRustQaWin32]::Address($root,$owner) -eq $initialAddress -and @(Rows $route | Where-Object { $_.completed -eq $true }).Count -gt $before }
    Pass-Step $step $route
    [pscustomobject]@{ status='PASS'; steps=$steps.ToArray() } | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $resultPath -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{ test=$step; result='FAIL'; error=$_.Exception.Message })
    [pscustomobject]@{ status='FAIL'; steps=$steps.ToArray() } | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath $resultPath -Encoding utf8
    throw
}
