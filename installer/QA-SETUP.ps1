param(
    [Parameter(Mandatory=$true)][string]$Installer,
    [Parameter(Mandatory=$true)][string]$SmokeScript,
    [ValidateSet('Chrome-Rust','Chrome-Rust CEF')][string]$AppName = 'Chrome-Rust',
    [string]$ShortcutRelativePath = 'Chrome-Rust beta.2.lnk',
    [ValidateSet('0.1.0-beta.2','0.1.0-beta.3','0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7')][string]$Version = '0.1.0-beta.2',
    [ValidateSet('x64','x86')][string]$Architecture='x64',
    [int]$TimeoutSeconds = 180
)
$ErrorActionPreference = 'Stop'
# Intentional hard limit: disposable GitHub-hosted CI, never run this on a user's real PC.
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$env:RUNNER_TEMP) {
    throw 'Interactive installer QA is restricted to a disposable Windows GitHub Actions runner.'
}
if ($TimeoutSeconds -lt 60 -or $TimeoutSeconds -gt 900) { throw 'Invalid installer timeout.' }
$setupExe = (Resolve-Path -LiteralPath $Installer).Path
$browserSmoke = (Resolve-Path -LiteralPath $SmokeScript).Path
if ([IO.Path]::IsPathRooted($ShortcutRelativePath) -or $ShortcutRelativePath -match '(^|[\\/])\.\.([\\/]|$)|:' -or
    [IO.Path]::GetExtension($ShortcutRelativePath) -ne '.lnk') { throw 'Unsafe shortcut path.' }
$shortcut = Join-Path ([Environment]::GetFolderPath('Programs')) $ShortcutRelativePath
if (Test-Path -LiteralPath $shortcut) { throw 'Existing shortcut makes this runner non-isolated.' }
$qa = Join-Path $env:RUNNER_TEMP ('ChromeRust-InstallerQA-' + [Guid]::NewGuid().ToString('N'))
$app = Join-Path $qa 'app'
$browserDir = Join-Path $app 'browser'
$browserExe = Join-Path $browserDir 'chrome-rust.exe'
$evidence = Join-Path $qa 'browser-evidence'
$report = Join-Path $qa 'installer-qa.json'
$installLog = Join-Path $qa 'install.log'
$uninstallLog = Join-Path $qa 'uninstall.log'
New-Item -ItemType Directory -Path $qa,$evidence | Out-Null
Write-Host "Installer QA evidence: $qa"
Add-Type -Path (Join-Path $PSScriptRoot 'InstallerNative.cs')
$results = New-Object System.Collections.Generic.List[object]
function Pass-Step([string]$Name) {
    $results.Add([pscustomobject]@{ test=$Name; result='PASS' })
    Write-Host "Installer QA PASS: $Name"
}
function Get-ProcessStartUtc($Proc) {
    try { return $Proc.StartTime.ToUniversalTime() } catch { return $null }
}
function Start-Tracked([string]$Executable, [string]$Arguments) {
    $started = (Get-Date).ToUniversalTime()
    $proc = Start-Process -FilePath $Executable -ArgumentList $Arguments -PassThru
    $time = Get-ProcessStartUtc $proc
    if (!$time) { $time = $started }
    $known = @{}
    $known[[int]$proc.Id] = $time
    return @{ Root=$proc; Known=$known; Started=$started }
}
function Get-LiveOwned($Tracking) {
    # Query only direct descendants of already-known test processes. Do not query command lines.
    $queue = New-Object System.Collections.Generic.Queue[int]
    foreach ($knownId in @($Tracking.Known.Keys)) { $queue.Enqueue([int]$knownId) }
    $visited = New-Object System.Collections.Generic.HashSet[int]
    $live = New-Object System.Collections.Generic.List[uint32]
    while ($queue.Count -gt 0) {
        $p = $queue.Dequeue()
        if (!$visited.Add($p)) { continue }
        if ($visited.Count -gt 128) { throw 'Excessive installer process tree.' }
        $current = Get-Process -Id $p -ErrorAction SilentlyContinue
        if ($current) {
            $actual = Get-ProcessStartUtc $current
            # A recycled PID is not an owned process and must not be used or followed.
            if (!$actual -or [Math]::Abs(($actual - $Tracking.Known[$p]).TotalSeconds) -gt 2) { continue }
            $live.Add([uint32]$p)
        }
        # A terminated parent can still have live descendants with that historical parent PID.
        $children = @(Get-CimInstance -ClassName Win32_Process -Filter "ParentProcessId = $p" -Property ProcessId,ParentProcessId,CreationDate -ErrorAction Stop)
        foreach ($child in $children) {
            $childId = [int]$child.ProcessId
            if ($childId -eq $p -or !$child.CreationDate) { continue }
            $creation = ([datetime]$child.CreationDate).ToUniversalTime()
            if ($creation -lt $Tracking.Started.AddSeconds(-1)) { continue }
            if (!$Tracking.Known.ContainsKey($childId)) { $Tracking.Known[$childId] = $creation }
            $queue.Enqueue($childId)
        }
    }
    return ,([uint32[]]$live.ToArray())
}
function Owned-Windows($Tracking) {
    $ids = Get-LiveOwned $Tracking
    if ($ids.Count -eq 0) { return @() }
    return @([InstallerQaNative]::Snapshot($ids))
}
function Trace-Owned($Tracking, $Windows) {
    $ids = Get-LiveOwned $Tracking
    $processes = @(foreach ($ownedId in $ids) {
        $p = Get-Process -Id $ownedId -ErrorAction SilentlyContinue
        if ($p) { "$($p.Id)/session$($p.SessionId)" }
    })
    $summary = @($Windows | ForEach-Object {
        $window = $_
        $controls = @($window.Controls | Where-Object { $_.ClassName -in @('Button','TButton','TNewButton','TNewPathEdit','TNewEdit') } | ForEach-Object { "$($_.ClassName):$($_.Text):$($_.Enabled)" })
        "$($window.Owner):$($window.ClassName):$($window.Visible):$($window.Title) [$($controls -join '; ')]"
    })
    Write-Host "Owned test processes: $($processes -join ', '); owned windows: $($summary -join ' | ')"
}
function Timeout-Owned($Tracking) {
    # No unrelated process or image-name kill. Re-check creation time before each PID.
    foreach ($ownedId in (Get-LiveOwned $Tracking)) {
        $proc = Get-Process -Id $ownedId -ErrorAction SilentlyContinue
        if (!$proc) { continue }
        $actual = Get-ProcessStartUtc $proc
        if ($actual -and [Math]::Abs(($actual - $Tracking.Known[[int]$ownedId]).TotalSeconds) -le 2) {
            Stop-Process -Id $ownedId -ErrorAction SilentlyContinue
        }
    }
}
function Text-Normal([string]$Text) { return [InstallerQaNative]::Normalize($Text) }
function Buttons($Window, [string]$Caption) {
    return @($Window.Controls | Where-Object {
        $_.Enabled -and $_.ClassName -in @('Button','TButton','TNewButton') -and (Text-Normal $_.Text) -eq $Caption
    })
}
function Click-Owned($Window,[string]$Caption) {
    $found = @(Buttons $Window $Caption)
    if ($found.Count -ne 1) { throw "Missing or ambiguous owned button: $Caption" }
    Write-Host "Clicking validated owned $($Window.ClassName) button: $Caption"
    [InstallerQaNative]::Click($Window,$found[0],$Caption)
}
function Fingerprint($Window) {
    return ([string]$Window.Handle + '|' + (($Window.Controls | ForEach-Object {
        "$($_.Handle):$($_.ClassName):$($_.Enabled):$($_.Text)"
    }) -join '|'))
}
function Destination-Visible($Window) {
    foreach ($control in $Window.Controls) {
        if ($control.ClassName -in @('Edit','TEdit','TNewEdit','TPathEdit','TNewPathEdit')) {
            if ($control.Text.TrimEnd('\') -eq $app.TrimEnd('\')) { return $true }
        }
        if ($control.ClassName -in @('TMemo','TNewMemo','TRichEditViewer') -and
            $control.Text.IndexOf($app,[StringComparison]::OrdinalIgnoreCase) -ge 0) { return $true }
    }
    return $false
}
function Root-ExitCode($Tracking) {
    $Tracking.Root.Refresh()
    if (!$Tracking.Root.HasExited) { throw 'Installer root still running.' }
    if ($Tracking.Root.ExitCode -ne 0) { throw "Installer root exit code: $($Tracking.Root.ExitCode)" }
}
function Drive-Installer($Tracking) {
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    $seenDestination=$false; $startedInstall=$false; $finished=$false
    $lastActionFingerprint=''; $count=0; $lastTrace=[DateTime]::MinValue; $lastState=''; $lastChange=(Get-Date)
    while ((Get-Date) -lt $deadline) {
        $windows=@(Owned-Windows $Tracking)
        $state = (($windows | ForEach-Object { Fingerprint $_ }) -join '|')
        if ($state -ne $lastState) { $lastState=$state; $lastChange=Get-Date; Trace-Owned $Tracking $windows; $lastTrace=Get-Date }
        elseif (((Get-Date)-$lastTrace).TotalSeconds -ge 5) { Trace-Owned $Tracking $windows; $lastTrace=Get-Date }
        $wizard=@($windows | Where-Object { $_.Visible -and $_.ClassName -eq 'TWizardForm' -and $_.Title -in @("Setup - $AppName","Setup - $AppName $Version") })
        $unexpected=@($windows | Where-Object { $_.Visible -and $_.ClassName -eq '#32770' })
        if ($unexpected.Count -gt 0) { throw 'Unexpected installer modal dialog; refusing to interact.' }
        if ($wizard.Count -gt 1) { throw 'Ambiguous installer wizard.' }
        if (!$startedInstall -and ((Get-Date)-$lastChange).TotalSeconds -gt 45) {
            Timeout-Owned $Tracking
            throw 'No interactive setup transition within 45 seconds. See owned window traces.'
        }
        if ($wizard.Count -eq 1) {
            $w=$wizard[0]
            if ((Destination-Visible $w) -and !$seenDestination) { $seenDestination=$true; Write-Host "Verified visible install destination: $app" }
            $fp=Fingerprint $w
            if ($fp -ne $lastActionFingerprint) {
                if (!$startedInstall -and @(Buttons $w 'Install').Count -eq 1) {
                    if (!$seenDestination) { throw 'Requested isolated destination never appeared in wizard; refusing Install.' }
                    Click-Owned $w 'Install'; $startedInstall=$true; $lastActionFingerprint=$fp; $count++
                } elseif (!$startedInstall -and (@(Buttons $w 'Next').Count + @(Buttons $w 'Next >').Count) -eq 1) {
                    # Inno modern wizard reports &Next; classic reports &Next >.
                    # Accept only one exact visible enabled Next button on the owned wizard.
                    $next = @(Buttons $w 'Next') + @(Buttons $w 'Next >')
                    Click-Owned $w (Text-Normal $next[0].Text); $lastActionFingerprint=$fp; $count++
                } elseif ($startedInstall -and !$finished -and @(Buttons $w 'Finish').Count -eq 1) {
                    if (!(Test-Path -LiteralPath $browserExe -PathType Leaf)) { throw 'Wizard Finish shown without installed executable.' }
                    if (@($w.Controls | Where-Object { $_.Text -match '^(Launch|Run) Chrome-Rust' }).Count -gt 0) {
                        throw 'Unexpected auto-launch option; installer QA requires no Run entry.'
                    }
                    Click-Owned $w 'Finish'; $finished=$true; $lastActionFingerprint=$fp; $count++
                }
                if ($count -gt 12) { throw 'Exceeded permitted wizard actions.' }
            }
        }
        if ((Get-LiveOwned $Tracking).Count -eq 0) {
            if (!$finished) { throw 'Installer exited before completing interactive wizard.' }
            Root-ExitCode $Tracking
            return
        }
        Start-Sleep -Milliseconds 250
    }
    Timeout-Owned $Tracking
    throw 'Installer wizard timed out; stopped only identified test-owned processes.'
}
function Modal-Text($Window) {
    return (($Window.Controls | Where-Object { $_.ClassName -eq 'Static' } |
             ForEach-Object {$_.Text}) -join ' ').Trim() -replace '\s+',' '
}
function Drive-Uninstaller($Tracking) {
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    $confirmed=$false; $successDialog=$false; $lastTrace=[DateTime]::MinValue
    $knownNames=@($AppName, "$AppName $Version")
    $confirmText=@($knownNames | ForEach-Object {"Are you sure you want to completely remove $_ and all of its components?"})
    $successText=@($knownNames | ForEach-Object {"$_ was successfully removed from your computer."})
    $knownTitles=@($knownNames | ForEach-Object {"$_ Uninstall"})
    while ((Get-Date) -lt $deadline) {
        $windows=@(Owned-Windows $Tracking)
        if (((Get-Date)-$lastTrace).TotalSeconds -ge 5) { Trace-Owned $Tracking $windows; $lastTrace=Get-Date }
        $modals=@($windows | Where-Object { $_.Visible -and $_.ClassName -eq '#32770' })
        foreach ($w in $modals) {
            if ($w.Title -notin $knownTitles) { throw 'Unexpected uninstaller dialog title; no click.' }
            $message=Modal-Text $w
            if (!$confirmed -and $message -in $confirmText -and @(Buttons $w 'Yes').Count -eq 1) {
                Click-Owned $w 'Yes'; $confirmed=$true
            } elseif ($confirmed -and !$successDialog -and $message -in $successText -and @(Buttons $w 'OK').Count -eq 1) {
                Click-Owned $w 'OK'; $successDialog=$true
            } elseif (($confirmed -and $message -in $confirmText) -or ($successDialog -and $message -in $successText)) {
                # Already invoked exact dialog; wait for its disappearance, never retry uncertain action.
            } else { throw 'Unexpected Chrome-Rust uninstall dialog text; refusing click.' }
        }
        if ((Get-LiveOwned $Tracking).Count -eq 0) {
            if (!$confirmed -or !$successDialog) { throw 'Uninstaller exited without expected confirmation and successful-completion dialog.' }
            Root-ExitCode $Tracking
            return
        }
        Start-Sleep -Milliseconds 250
    }
    Timeout-Owned $Tracking
    throw 'Interactive uninstaller timed out; stopped only identified test-owned processes.'
}

$phase='install'
# Fresh markers in the runner's default locations also verify the installer
# never treats application data or user downloads as installed program files.
$defaultPreserve=@(
    (Join-Path $env:LOCALAPPDATA 'ChromeRust/installer-qa-preserve.txt'),
    (Join-Path $env:USERPROFILE 'Downloads/Chrome-Rust/installer-qa-preserve.txt')
)
foreach ($marker in $defaultPreserve) {
    if (Test-Path -LiteralPath $marker) { throw 'Unexpected previous preservation marker; refuse overwrite.' }
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $marker) | Out-Null
    [IO.File]::WriteAllText($marker,'preserve isolated CEF QA data',[Text.Encoding]::ASCII)
}
$oldTemp=$env:TEMP; $oldTmp=$env:TMP
try {
    # No silent switches. /DIR is verified on screen before pressing Install.
    $install=Start-Tracked $setupExe ('/LANG=en /DIR="{0}" /LOG="{1}"' -f $app,$installLog)
    Drive-Installer $install
    if (!(Test-Path -LiteralPath $browserExe -PathType Leaf)) { throw 'Browser executable absent after installation.' }
    if (!(Test-Path -LiteralPath $shortcut -PathType Leaf)) { throw 'Expected current-user shortcut absent.' }
    $shell=New-Object -ComObject WScript.Shell
    $link=$shell.CreateShortcut($shortcut)
    if ([IO.Path]::GetFullPath($link.TargetPath) -ne [IO.Path]::GetFullPath($browserExe)) { throw 'Shortcut target mismatch.' }
    if ($Version -in @('0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7')) {
        $icon=[string]$link.IconLocation
        if ($icon -notmatch '^(.*),\s*0$') { throw 'Unexpected versioned shortcut icon index.' }
        $iconFile=$Matches[1].Trim().Trim('"')
        if ([IO.Path]::GetFullPath($iconFile) -ne [IO.Path]::GetFullPath((Join-Path $browserDir 'brand.ico')) -or
            !(Test-Path -LiteralPath $iconFile -PathType Leaf)) { throw 'Beta.4 shortcut did not reference the verified bundled brand icon.' }
        Pass-Step 'owned shortcut references bundled brand icon'
    }
    Pass-Step 'interactive install and owned shortcut'

    $phase='installed CEF smoke'
    $env:TEMP=$evidence; $env:TMP=$evidence
    & $browserSmoke -Exe $browserExe -Architecture $Architecture -StartupSeconds 120 -Extended
    $env:TEMP=$oldTemp; $env:TMP=$oldTmp
    Pass-Step 'installed browser extended local CEF smoke and normal exit'

    $phase='profile/download preservation markers'
    $browserRuns=@(Get-ChildItem -LiteralPath $evidence -Directory -Filter 'ChromeRust-QA-*')
    if ($browserRuns.Count -ne 1) { throw 'Expected exactly one isolated installed-browser test run.' }
    $runDir=$browserRuns[0].FullName
    $preserve=@((Join-Path $runDir 'profile/preservation-marker.txt'),(Join-Path $runDir 'downloads/preservation-marker.txt'))
    foreach ($marker in $preserve) {
        if (!(Test-Path -LiteralPath (Split-Path -Parent $marker) -PathType Container)) { throw 'Missing isolated smoke profile or download directory.' }
        [IO.File]::WriteAllText($marker,'preserve isolated CEF QA data',[Text.Encoding]::ASCII)
    }
    Pass-Step 'created isolated profile and download markers'

    $phase='uninstall'
    $uninstaller=Join-Path $app 'unins000.exe'
    if (!(Test-Path -LiteralPath $uninstaller -PathType Leaf)) { throw 'Expected exact Inno uninstaller missing.' }
    # Normal interactive confirmation and completion dialogs. No silent switches.
    $uninstall=Start-Tracked $uninstaller ('/LOG="{0}"' -f $uninstallLog)
    Drive-Uninstaller $uninstall
    $until=(Get-Date).AddSeconds(30)
    while (((Test-Path -LiteralPath $app) -or (Test-Path -LiteralPath $shortcut)) -and (Get-Date) -lt $until) {
        Start-Sleep -Milliseconds 300
    }
    if ((Test-Path -LiteralPath $app) -or (Test-Path -LiteralPath $shortcut)) { throw 'Owned app directory or shortcut remains after uninstall.' }
    foreach ($marker in @($preserve) + @($defaultPreserve)) {
        if (!(Test-Path -LiteralPath $marker -PathType Leaf) -or
            [IO.File]::ReadAllText($marker,[Text.Encoding]::ASCII) -ne 'preserve isolated CEF QA data') {
            throw 'Isolated profile/download marker was changed or removed by uninstall.'
        }
    }
    Pass-Step 'interactive uninstall removed app/shortcut, preserved separate test profile/downloads'
    [pscustomobject]@{ status='PASS'; tests=$results.ToArray(); installer_sha256=(Get-FileHash -LiteralPath $setupExe -Algorithm SHA256).Hash.ToLowerInvariant() } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $report -Encoding utf8
} catch {
    $results.Add([pscustomobject]@{ test=$phase; result='FAIL'; error=$_.Exception.Message })
    [pscustomobject]@{ status='FAIL'; tests=$results.ToArray() } | ConvertTo-Json -Depth 5 |
        Set-Content -LiteralPath $report -Encoding utf8
    throw
} finally {
    $env:TEMP=$oldTemp; $env:TMP=$oldTmp
    # Leave only our markers for runner disposal; never delete existing data or directories.
    # Evidence is intentionally retained. No recursive deletion, registry cleanup, or global process kill.
}
