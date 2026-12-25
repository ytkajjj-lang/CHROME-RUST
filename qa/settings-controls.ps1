param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$ProfileDirectory,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [Parameter(Mandatory=$true)][string]$Exe,
    [int]$TimeoutSeconds=90
)
$ErrorActionPreference='Stop'
# Update HTTP requests go only through the browser's real own-repository check.
# Do not run even this test against personal desktop/session/profile.
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or
    $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $TimeoutSeconds -lt 30 -or $TimeoutSeconds -gt 120) {
    throw 'Settings update QA requires disposable hosted Windows CI and bounded timeout.'
}
$base=[string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or $Manifest.start_url -ne ($base+'/one')) { throw 'Only the local fixture is allowed.' }
$qa=(Resolve-Path -LiteralPath $QaDirectory).Path
if ((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or $qa -ne (Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa))) { throw 'Unexpected isolated settings root.' }
foreach ($path in @($qa,$ProfileDirectory,$DownloadDirectory,$RequestLog)) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Reparse point in QA paths.' }
}
$profile=(Resolve-Path -LiteralPath $ProfileDirectory).Path
$downloadRoot=(Resolve-Path -LiteralPath $DownloadDirectory).Path
$log=(Resolve-Path -LiteralPath $RequestLog).Path
if ($profile -ne (Join-Path $qa 'profile') -or $downloadRoot -ne (Join-Path $qa 'downloads') -or $log -ne (Join-Path $qa 'requests.jsonl')) { throw 'Fixture paths escaped isolated root.' }
$exePath=(Resolve-Path -LiteralPath $Exe).Path
if ((Split-Path -Leaf $exePath) -ne 'chrome-rust.exe') { throw 'Expected verified bundle bootstrap.' }
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
if (-not ('ChromeRustQaLongPage' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'LongPageWin32.cs') }
$sessionPath=Join-Path $profile 'session.json'
$evidence=Join-Path $qa 'settings-controls.json'
$steps=New-Object 'System.Collections.Generic.List[object]'
$step='setup'
$restarted=New-Object 'System.Collections.Generic.List[System.Diagnostics.Process]'
$owner=[uint32]$Browser.Id
$root=[IntPtr]$Browser.MainWindowHandle
[ChromeRustQaWin32]::ValidateRoot($root,$owner)
$initial='Проверка обновлений ещё не выполнялась.'
$pending='Проверяем официальный GitHub релиз…'
$off='Проверять новые версии браузера при запуске (без скачивания/установки): выключено'
$on='Проверять новые версии браузера при запуске (без скачивания/установки): включено'
function Pass-Step([string]$Label,[object]$Details=$null) {
    $steps.Add([pscustomobject]@{test=$Label;result='PASS';details=$Details})
    Write-Host "Settings: PASS $Label"
}
function Completed([string]$Route,[int]$Status=200) {
    return @(Get-Content -LiteralPath $log | ForEach-Object { try { $_|ConvertFrom-Json -ErrorAction Stop } catch {} } | Where-Object {
        $_.route -eq $Route -and $_.method -eq 'GET' -and $_.status -eq $Status -and $_.completed -eq $true
    }).Count
}
function Wait-Until([System.Diagnostics.Process]$Process,[string]$Label,[scriptblock]$Predicate) {
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $Process.Refresh()
        if ($Process.HasExited) { throw "Browser exited during $Label ($($Process.ExitCode))" }
        if (& $Predicate) { return }
        Start-Sleep -Milliseconds 150
    }
    throw "Timeout waiting for $Label"
}
function Pref-Is([bool]$Enabled) {
    try {
        $s=Get-Content -LiteralPath $sessionPath -Raw -ErrorAction Stop|ConvertFrom-Json -ErrorAction Stop
        return $s.version -eq 1 -and $s.prefs.check_updates_on_start -is [bool] -and
            $s.prefs.check_updates_on_start -eq $Enabled -and @($s.tabs).Count -eq 1 -and
            $s.active -eq 0 -and $s.tabs[0].url -eq ($base+'/one')
    } catch { return $false }
}
function Open-Settings([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue) {
    if (![ChromeRustQaWin32]::SettingsPanelOpen($Window,$PidValue)) {
        [ChromeRustQaWin32]::ToggleSettingsPanel($Window,$PidValue)
    }
    Wait-Until $Process 'owned Settings header' { [ChromeRustQaWin32]::SettingsPanelOpen($Window,$PidValue) }
}
function Status-Class([string]$Status) {
    if ($Status -eq $initial) { return 'NOT_CHECKED' }
    if ($Status -eq $pending) { return 'CHECKING' }
    if ($Status -eq 'Более новой проверенной beta для этой архитектуры нет.') { return 'NO_NEW_BETA' }
    if ($Status -eq 'Официальная опубликованная beta проверена и старше локальной версии. Понижение не предлагается.') { return 'VERIFIED_OLDER_CHANNEL' }
    if ($Status -match '^Доступна beta v?[0-9]+\.[0-9]+\.[0-9]+-beta\.[0-9]+\. Хеш из API совпал с опубликованным SHA-256\. Файл не скачан и не проверен; beta может быть неподписанной\.$') { return 'VERIFIED_NEW_BETA' }
    if ($Status -match '^Не удалось проверить обновления: .+$') { return 'EXPLICIT_CHECK_ERROR' }
    if ($Status -eq 'Не удалось запустить проверку обновлений.') { throw 'Update worker failed to start (not a reachability skip).' }
    throw 'Unexpected update status; no success or arbitrary error accepted.'
}
function Complete-Check([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue,[string]$Kind) {
    Wait-Until $Process "$Kind actual update check terminal status" {
        $state=Status-Class ([ChromeRustQaWin32]::SettingsStatus($Window,$PidValue))
        if ($state -in @('NOT_CHECKED','CHECKING')) { return $false }
        ([ChromeRustQaWin32]::SettingsReleaseAvailable($Window,$PidValue) -eq ($state -eq 'VERIFIED_NEW_BETA'))
    }
    $safeStatus=[ChromeRustQaWin32]::SettingsStatus($Window,$PidValue)
    $state=Status-Class $safeStatus
    if ([ChromeRustQaWin32]::SettingsReleaseAvailable($Window,$PidValue) -ne ($state -eq 'VERIFIED_NEW_BETA')) { throw 'Unexpected release-open control state.' }
    if ($state -eq 'EXPLICIT_CHECK_ERROR') { throw "Actual own GitHub update check did not verify release + checksum: $safeStatus" }
    Write-Host "Settings $Kind check outcome: $state (real metadata and checksum verified; no installer downloaded)"
    return $state
}
function Capture-View([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue,[string]$Name,[bool]$Panel,[switch]$ComposedCaption) {
    if ([ChromeRustQaWin32]::SettingsPanelOpen($Window,$PidValue) -ne $Panel -or
        [ChromeRustQaWin32]::Address($Window,$PidValue) -ne ($base+'/one')) { throw 'Incorrect owned fixture screenshot state.' }
    $winPS=Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe'
    $helper=Join-Path $PSScriptRoot 'CaptureOwnedWindow.ps1'
    $output=Join-Path $qa $Name
    try {
        $started=$Process.StartTime.ToUniversalTime().ToString('o')
        Start-Sleep -Milliseconds 250
        $captureArgs=@('-NoProfile','-NonInteractive','-STA','-File',('"' + $helper + '"'),'-RootHandle',([string]$Window.ToInt64()),'-OwnerPid',([string]$PidValue),'-StartedUtc',$started,'-OutputPath',('"' + $output + '"'))
        if($ComposedCaption){$captureArgs+= '-ComposedCaption'}
        $capture=Start-Process -FilePath $winPS -ArgumentList $captureArgs -PassThru -WindowStyle Hidden
        try {
            $ok=$capture.WaitForExit(15000)
            if (!$ok) { Stop-Process -Id $capture.Id -Force -ErrorAction SilentlyContinue }
            if ($ok -and $capture.ExitCode -eq 0 -and (Test-Path -LiteralPath $output -PathType Leaf)) { return 'CAPTURED' }
        } finally { $capture.Dispose() }
    } catch { }
    return 'UNAVAILABLE'
}
function Capture-CaptionEvidence([string]$Name) {
    $printed=Capture-View $Browser $root $owner ("native-window-caption-"+$Name+".png") $false
    $composed=Capture-View $Browser $root $owner ("native-window-caption-"+$Name+"-composed.png") $false -ComposedCaption
    # Evidence is optional: the strict HWND geometry gate still runs even
    # if hosted sessions prevent PrintWindow or composed desktop access.
    return @{print_window=$printed;composed_caption=$composed;composed_band_dip=80;composed_side_inset_dip=16;visual_review='MANUAL'}
}
function Capture-Wide([System.Diagnostics.Process]$Process,[IntPtr]$Window,[uint32]$PidValue,[string]$Name,[bool]$Panel) {
    $original=[ChromeRustQaLongPage]::CaptureBounds($Window,$PidValue)
    try {
        # Resize only this verified fixture HWND. No desktop display-mode or DPI change.
        [ChromeRustQaLongPage]::SetCaptureBounds($Window,$PidValue,[int[]]@($original[0],$original[1],1920,1080))
        $size=[ChromeRustQaLongPage]::CaptureBounds($Window,$PidValue)
        if ($size[2] -ne 1920 -or $size[3] -ne 1080) { return 'UNAVAILABLE' }
        return Capture-View $Process $Window $PidValue $Name $Panel
    } catch {
        Write-Host "Wide owned capture unavailable ($($_.Exception.Message))"
        return 'UNAVAILABLE'
    } finally {
        [ChromeRustQaLongPage]::SetCaptureBounds($Window,$PidValue,$original)
        $restored=[ChromeRustQaLongPage]::CaptureBounds($Window,$PidValue)
        if (($restored -join ',') -ne ($original -join ',')) { throw 'Owned screenshot window bounds did not restore.' }
    }
}
function Close-One([System.Diagnostics.Process]$Process) {
    # Never click arbitrary modals. No external page was opened and only one
    # local fixture tab exists; any unexpected prompt fails.
    if (!$Process.CloseMainWindow() -or !$Process.WaitForExit($TimeoutSeconds*1000)) { throw 'Settings fixture refused normal exit.' }
    $Process.Refresh()
    if ($Process.ExitCode -ne 0) { throw "Settings fixture exit code $($Process.ExitCode)." }
}
function Start-Restored([bool]$Expected) {
    $oneBefore=Completed '/one';$jsBefore=Completed '/render-ready' 204
    $proc=Start-Process -FilePath $exePath -ArgumentList @('--profile-dir',('"' + $profile + '"'),'--download-dir',('"' + $downloadRoot + '"')) -WorkingDirectory (Split-Path -Parent $exePath) -PassThru
    $restarted.Add($proc)
    $procOwner=[uint32]$proc.Id
    Wait-Until $proc 'restored local fixture and preference' {
        $newWindow=[IntPtr]$proc.MainWindowHandle
        if ($newWindow -eq [IntPtr]::Zero) { return $false }
        [ChromeRustQaWin32]::ValidateRoot($newWindow,$procOwner)
        (Completed '/one') -gt $oneBefore -and (Completed '/render-ready' 204) -gt $jsBefore -and (Pref-Is $Expected)
    }
    return $proc
}
function Same-Edges([int[]]$A,[int[]]$B) {
    if($A.Count -ne 4 -or $B.Count -ne 4){return $false}
    for($i=0;$i -lt 4;$i++){if([Math]::Abs($A[$i]-$B[$i]) -gt 2){return $false}}
    return $true
}
try {
    $step='native caption controls, actual drag gap and retained resize frame'
    Wait-Until $Browser 'initial real caption buttons' { [ChromeRustQaWin32]::CaptionMatches($root,$owner,$false) }
    Pass-Step 'initial caption visual evidence status (not a visual pass)' (Capture-CaptionEvidence 'start')
    $normal=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    if($normal.Maximized){throw 'Fresh fixture should have a normal restored window.'}
    $hits=[ChromeRustQaLongPage]::CaptionHits($root,$owner)
    Pass-Step $step @{normal=$normal;hits=$hits;limitation='Direct owned WM_NCHITTEST results, not physical drag/Snap gesture.'}

    $step='native window system menu opens and dismisses on owned GUI thread'
    if([ChromeRustQaLongPage]::SystemMenuActive($root,$owner)){throw 'Unexpected active system menu before test.'}
    [ChromeRustQaLongPage]::OpenSystemMenu($root,$owner)
    try {
        Wait-Until $Browser 'actual owned Windows system menu loop' { [ChromeRustQaLongPage]::SystemMenuActive($root,$owner) }
    } finally { [ChromeRustQaLongPage]::CancelSystemMenu($root,$owner) }
    Wait-Until $Browser 'owned native menu dismissed' { ![ChromeRustQaLongPage]::SystemMenuActive($root,$owner) }
    Pass-Step $step @{window_menu_commands_verified=$true;owned_system_menu_open_then_closed=$true;physical_alt_space='NOT_PROVEN'}

    $step='single caption after actual restored-window resize'
    $originalBounds=[ChromeRustQaLongPage]::CaptureBounds($root,$owner)
    try {
        # Scale the new test bounds using the actual window DPI. Resize only the
        # owned fixture HWND, without changing the display resolution or DPI.
        $delta=[int][Math]::Ceiling(48*$normal.Dpi/96.0)
        $minWidth=[int][Math]::Ceiling(420*$normal.Dpi/96.0)
        $width=if($originalBounds[2]-$delta -ge $minWidth){$originalBounds[2]-$delta}else{$originalBounds[2]+$delta}
        $wanted=[int[]]@($originalBounds[0],$originalBounds[1],$width,$originalBounds[3])
        [ChromeRustQaLongPage]::SetCaptureBounds($root,$owner,$wanted)
        $actual=[ChromeRustQaLongPage]::CaptureBounds($root,$owner)
        if(($actual -join ',') -ne ($wanted -join ',') -or $actual[2] -eq $originalBounds[2]){throw 'No actual requested change to the owned window width.'}
        $resized=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
        $resizedHits=[ChromeRustQaLongPage]::CaptionHits($root,$owner)
    } finally { [ChromeRustQaLongPage]::SetCaptureBounds($root,$owner,$originalBounds) }
    $afterResize=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    if(!(Same-Edges $afterResize.Outer $normal.Outer) -or !(Same-Edges $afterResize.Client $normal.Client)){throw 'Resize did not restore original frame geometry.'}
    Pass-Step $step @{resized=$resized;resize_hits=$resizedHits;restored=$afterResize}

    $step='native caption maximize and restore'
    [ChromeRustQaWin32]::ClickCaption($root,$owner,8,$false)
    Wait-Until $Browser 'maximized OS state, work-area client and real restore label' {
        [ChromeRustQaLongPage]::Zoomed($root,$owner) -and [ChromeRustQaWin32]::CaptionMatches($root,$owner,$true) -and [ChromeRustQaLongPage]::MeasureCaption($root,$owner).WorkAreaMatches
    }
    $maximized=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    [ChromeRustQaWin32]::ClickCaption($root,$owner,8,$true)
    Wait-Until $Browser 'normal restored caption and actual original client bounds' {
        ![ChromeRustQaLongPage]::Zoomed($root,$owner) -and [ChromeRustQaWin32]::CaptionMatches($root,$owner,$false) -and (Same-Edges ([ChromeRustQaLongPage]::MeasureCaption($root,$owner).Client) $normal.Client)
    }
    $restored=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    if(!(Same-Edges $restored.Outer $normal.Outer)){throw 'Caption restore did not restore actual prior outer bounds.'}
    Pass-Step $step @{maximized=$maximized;restored=$restored;native_work_area_verified=$true;edge_tolerance_px=2;physical_snap='NOT_PROVEN'}

    $step='native caption minimize and owned restore'
    [ChromeRustQaWin32]::ClickCaption($root,$owner,7,$false)
    Wait-Until $Browser 'real minimized OS state' { [ChromeRustQaLongPage]::Minimized($root,$owner) }
    [ChromeRustQaLongPage]::Restore($root,$owner)
    Wait-Until $Browser 'owned normal restore and caption visible' {
        ![ChromeRustQaLongPage]::Minimized($root,$owner) -and ![ChromeRustQaLongPage]::Zoomed($root,$owner) -and [ChromeRustQaWin32]::CaptionMatches($root,$owner,$false) -and (Same-Edges ([ChromeRustQaLongPage]::MeasureCaption($root,$owner).Client) $normal.Client)
    }
    Pass-Step $step @{minimized_observed=$true;restored=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)}

    $step='F11 native caption hidden and restored'
    [ChromeRustQaLongPage]::F11($root,$owner)
    Wait-Until $Browser 'caption and address hidden during fullscreen' {
        if(![ChromeRustQaWin32]::CaptionVisibility($root,$owner,$false) -or [ChromeRustQaLongPage]::AddressVisible($root,$owner)){return $false}
        try{$pane=[ChromeRustQaLongPage]::Pane($root,$owner);return ($pane[1] -eq $pane[3] -and $pane[2] -eq $pane[4])}catch{return $false}
    }
    $fullscreen=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$true)
    [ChromeRustQaLongPage]::F11($root,$owner)
    Wait-Until $Browser 'normal caption and original address visible again' {
        [ChromeRustQaWin32]::CaptionMatches($root,$owner,$false) -and [ChromeRustQaLongPage]::AddressVisible($root,$owner) -and (Same-Edges ([ChromeRustQaLongPage]::MeasureCaption($root,$owner).Client) $normal.Client)
    }
    if([ChromeRustQaWin32]::Address($root,$owner) -ne ($base+'/one')){throw 'Caption/F11 changed local fixture address.'}
    Pass-Step 'F11 restored caption visual evidence status (not a visual pass)' (Capture-CaptionEvidence 'f11')
    $afterF11=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    if($afterF11.Style -ne $normal.Style -or !(Same-Edges $afterF11.Outer $normal.Outer)){throw 'F11 exit did not restore the original style and outer frame.'}
    Pass-Step $step @{caption_hidden=$true;fullscreen=$fullscreen;restored=$afterF11}

    $step='F11 native fullscreen round trip from maximized window'
    [ChromeRustQaWin32]::ClickCaption($root,$owner,8,$false)
    Wait-Until $Browser 'maximized restored-caption state before F11' {
        [ChromeRustQaLongPage]::Zoomed($root,$owner) -and [ChromeRustQaWin32]::CaptionMatches($root,$owner,$true) -and [ChromeRustQaLongPage]::MeasureCaption($root,$owner).WorkAreaMatches
    }
    $beforeMaxF11=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    [ChromeRustQaLongPage]::F11($root,$owner)
    Wait-Until $Browser 'maximized-to-F11 caption hidden and native CEF viewport fills client' {
        if(![ChromeRustQaWin32]::CaptionVisibility($root,$owner,$false) -or [ChromeRustQaLongPage]::AddressVisible($root,$owner)){return $false}
        try{$pane=[ChromeRustQaLongPage]::Pane($root,$owner);return ($pane[1] -eq $pane[3] -and $pane[2] -eq $pane[4])}catch{return $false}
    }
    $fullFromMax=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$true)
    [ChromeRustQaLongPage]::F11($root,$owner)
    Wait-Until $Browser 'F11 exit restored maximized state and native address' {
        [ChromeRustQaLongPage]::Zoomed($root,$owner) -and [ChromeRustQaWin32]::CaptionMatches($root,$owner,$true) -and [ChromeRustQaLongPage]::AddressVisible($root,$owner) -and [ChromeRustQaLongPage]::MeasureCaption($root,$owner).WorkAreaMatches
    }
    $afterMaxF11=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    if($afterMaxF11.Style -ne $beforeMaxF11.Style -or !(Same-Edges $afterMaxF11.Client $beforeMaxF11.Client) -or !(Same-Edges $afterMaxF11.Outer $beforeMaxF11.Outer)){throw 'F11 exit did not restore the maximized style and exact prior geometry.'}
    [ChromeRustQaWin32]::ClickCaption($root,$owner,8,$true)
    Wait-Until $Browser 'normal style and placement after maximized F11 round trip' {
        ![ChromeRustQaLongPage]::Zoomed($root,$owner) -and [ChromeRustQaWin32]::CaptionMatches($root,$owner,$false) -and (Same-Edges ([ChromeRustQaLongPage]::MeasureCaption($root,$owner).Client) $normal.Client)
    }
    $afterMaxRestore=[ChromeRustQaLongPage]::AssertCaptionFrame($root,$owner,$false)
    if($afterMaxRestore.Style -ne $normal.Style -or !(Same-Edges $afterMaxRestore.Outer $normal.Outer) -or [ChromeRustQaWin32]::Address($root,$owner) -ne ($base+'/one')){throw 'Wrong normal placement or fixture after maximized F11 round trip.'}
    Pass-Step $step @{maximized_before=$beforeMaxF11;fullscreen=$fullFromMax;maximized_restored=$afterMaxF11;normal_restored=$afterMaxRestore}

    $step='clean toolbar, idle status hidden and no reserved viewport footer'
    [ChromeRustQaWin32]::AssertCleanToolbar($root,$owner)
    Wait-Until $Browser 'actual hidden idle status' {[ChromeRustQaWin32]::IdleStatusHidden($root,$owner)}
    $footer=[ChromeRustQaLongPage]::FooterFree($root,$owner)
    Pass-Step $step @{native_toolbar_ids=@(17,18,19,30,41);removed_close_id=16;hidden_relocated_ids=@(20,21,22,25);idle_status_hidden=$true;viewport_bottom=$footer[0];root_client_bottom=$footer[1]}

    $step='relocated settings resource actions and meaningful toast overlay'
    $resourceOne=Completed '/one';$resourceReady=Completed '/render-ready' 204
    Open-Settings $Browser $root $owner
    [ChromeRustQaWin32]::OpenResourceCategory($root,$owner)
    Wait-Until $Browser 'actual visible unload resource control' {[ChromeRustQaWin32]::RevealSettingsRow($root,$owner,21,$true)}
    $toastTimer=[Diagnostics.Stopwatch]::StartNew()
    [ChromeRustQaWin32]::ClickMovedResource($root,$owner,21)
    Wait-Until $Browser 'visible last-tab unload protection' {[ChromeRustQaWin32]::StatusVisible($root,$owner) -and [ChromeRustQaWin32]::SecurityStatus($root,$owner) -eq 'Для выгрузки оставьте ещё одну вкладку.'}
    $toastFooter=[ChromeRustQaLongPage]::FooterFree($root,$owner)
    Wait-Until $Browser 'resource protection toast expired, base text remains' {![ChromeRustQaWin32]::StatusVisible($root,$owner) -and [ChromeRustQaWin32]::SecurityStatus($root,$owner) -eq 'Для выгрузки оставьте ещё одну вкладку.'}
    $toastTimer.Stop();$toastMs=$toastTimer.ElapsedMilliseconds
    if($toastMs -lt 2500 -or $toastMs -gt 10000){throw "Unexpected action toast duration ($toastMs ms)."}
    Wait-Until $Browser 'actual visible fullscreen resource control' {[ChromeRustQaWin32]::RevealSettingsRow($root,$owner,22,$true)}
    [ChromeRustQaWin32]::ClickMovedResource($root,$owner,22)
    Wait-Until $Browser 'resource fullscreen hides native chrome' {
        if(![ChromeRustQaWin32]::CaptionVisibility($root,$owner,$false) -or [ChromeRustQaLongPage]::AddressVisible($root,$owner)){return $false}
        try{$pane=[ChromeRustQaLongPage]::Pane($root,$owner);return ($pane[1] -eq $pane[3] -and $pane[2] -eq $pane[4])}catch{return $false}
    }
    [ChromeRustQaLongPage]::F11($root,$owner)
    Wait-Until $Browser 'restored native chrome and fixture' {[ChromeRustQaWin32]::CaptionMatches($root,$owner,$false) -and [ChromeRustQaLongPage]::AddressVisible($root,$owner) -and [ChromeRustQaWin32]::Address($root,$owner) -eq ($base+'/one')}
    if([ChromeRustQaWin32]::SettingsPanelOpen($root,$owner)){[ChromeRustQaWin32]::ToggleSettingsPanel($root,$owner)}
    Wait-Until $Browser 'Settings closed after resource actions' {![ChromeRustQaWin32]::SettingsPanelOpen($root,$owner)}
    [ChromeRustQaWin32]::AssertCleanToolbar($root,$owner)
    if((Completed '/one') -ne $resourceOne -or (Completed '/render-ready' 204) -ne $resourceReady){throw 'Moved resource actions unexpectedly reloaded the local page.'}
    Pass-Step $step @{last_tab_protected=$true;toast_visible_then_expired=$true;toast_elapsed_ms=$toastMs;viewport_bottom_while_toast=$toastFooter[0];root_client_bottom_while_toast=$toastFooter[1];real_settings_fullscreen=$true;f11_restored=$true}

    $step='default startup update check off with idle status and no verified release action'
    $browserSmall=Capture-View $Browser $root $owner 'native-window-browser.png' $false
    $browserWide=Capture-Wide $Browser $root $owner 'native-window-browser-wide.png' $false
    Open-Settings $Browser $root $owner
    Wait-Until $Browser 'default off persisted' { Pref-Is $false }
    if ([ChromeRustQaWin32]::SettingsAutoText($root,$owner) -ne $off -or
        (Status-Class ([ChromeRustQaWin32]::SettingsStatus($root,$owner))) -ne 'NOT_CHECKED' -or
        [ChromeRustQaWin32]::SettingsReleaseAvailable($root,$owner)) { throw 'Fresh settings not default-off/unchecked.' }
    $screenshot=Capture-View $Browser $root $owner 'native-window-settings.png' $true
    $settingsWide=Capture-Wide $Browser $root $owner 'native-window-settings-wide.png' $true
    Pass-Step $step @{owned_hwnd_capture=$screenshot;browser_small=$browserSmall;browser_wide=$browserWide;settings_wide=$settingsWide;limitation='Best-effort owned HWND PrintWindow, not actual monitor-mode or visual acceptance.'}

    $step='manual Check Now executes real own GitHub update check while startup off'
    [ChromeRustQaWin32]::PostSettingsAction($root,$owner,'check')
    $manual=Complete-Check $Browser $root $owner 'manual'
    if (!(Pref-Is $false)) { throw 'Manual check unexpectedly changed startup permission.' }
    Pass-Step $step @{network_outcome=$manual;release_action_clicked=$false}

    $step='explicit opt-in consent persists startup check on'
    [ChromeRustQaWin32]::PostSettingsAction($root,$owner,'enable')
    Wait-Until $Browser 'exact startup update opt-in modal' { [ChromeRustQaWin32]::ConfirmOwnedUpdateOptIn($root,$owner) }
    Wait-Until $Browser 'enabled preference and caption' { (Pref-Is $true) -and [ChromeRustQaWin32]::SettingsAutoText($root,$owner) -eq $on }
    Close-One $Browser
    if (!(Pref-Is $true)) { throw 'Enabled preference did not survive normal close.' }
    Pass-Step $step

    $step='real restart restores opt-in and performs startup update check'
    $enabledRun=Start-Restored $true
    $enabledOwner=[uint32]$enabledRun.Id;$enabledRoot=[IntPtr]$enabledRun.MainWindowHandle
    Open-Settings $enabledRun $enabledRoot $enabledOwner
    if ([ChromeRustQaWin32]::SettingsAutoText($enabledRoot,$enabledOwner) -ne $on) { throw 'Restart did not restore enabled control.' }
    $automatic=Complete-Check $enabledRun $enabledRoot $enabledOwner 'startup'
    Pass-Step $step @{network_outcome=$automatic;release_action_clicked=$false}

    $step='disable persisted; next real restart remains off and unchecked'
    [ChromeRustQaWin32]::PostSettingsAction($enabledRoot,$enabledOwner,'disable')
    Wait-Until $enabledRun 'disabled preference and caption' { (Pref-Is $false) -and [ChromeRustQaWin32]::SettingsAutoText($enabledRoot,$enabledOwner) -eq $off }
    Close-One $enabledRun
    $disabledRun=Start-Restored $false
    $disabledOwner=[uint32]$disabledRun.Id;$disabledRoot=[IntPtr]$disabledRun.MainWindowHandle
    Open-Settings $disabledRun $disabledRoot $disabledOwner
    if ([ChromeRustQaWin32]::SettingsAutoText($disabledRoot,$disabledOwner) -ne $off -or
        (Status-Class ([ChromeRustQaWin32]::SettingsStatus($disabledRoot,$disabledOwner))) -ne 'NOT_CHECKED' -or
        [ChromeRustQaWin32]::SettingsReleaseAvailable($disabledRoot,$disabledOwner)) { throw 'Disabled restart unexpectedly checked or exposed a release.' }
    Pass-Step $step

    # These are actual native controls on the local /one fixture. Configuration
    # changes must not navigate/reload it and no provider search is submitted.
    $step='search section applies providers locally and rejects malformed template'
    $oneBefore=Completed '/one'; $readyBefore=Completed '/render-ready' 204
    function Read-Prefs { try { (Get-Content -LiteralPath $sessionPath -Raw -ErrorAction Stop | ConvertFrom-Json -ErrorAction Stop).prefs } catch { $null } }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,49)
    Wait-Until $disabledRun 'native search section fields' { [ChromeRustQaWin32]::Beta5EditorVisible($disabledRoot,$disabledOwner,57) -and [ChromeRustQaWin32]::Beta5EditorVisible($disabledRoot,$disabledOwner,58) }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,54)
    Wait-Until $disabledRun 'Google configuration persisted without search' { (Read-Prefs).search_provider -eq 'google' -and [ChromeRustQaWin32]::Beta5EditorText($disabledRoot,$disabledOwner,52) -eq 'Текущий поисковик: www.google.com' }
    [ChromeRustQaWin32]::SetBeta5EditorFixture($disabledRoot,$disabledOwner,57,'http://search.example.org/find?q={query}')
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,58)
    Wait-Until $disabledRun 'malformed custom template rejected' { [ChromeRustQaWin32]::StatusVisible($disabledRoot,$disabledOwner) -and [ChromeRustQaWin32]::SecurityStatus($disabledRoot,$disabledOwner) -like 'Нужен адрес HTTPS*' }
    if ((Read-Prefs).search_provider -ne 'google') { throw 'Invalid provider changed committed preferences.' }
    [ChromeRustQaWin32]::SetBeta5EditorFixture($disabledRoot,$disabledOwner,57,'https://search.example.org/find?q={query}')
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,58)
    Wait-Until $disabledRun 'validated custom provider stored (without search)' { (Read-Prefs).search_provider.custom -eq 'https://search.example.org/find?q={query}' -and [ChromeRustQaWin32]::Beta5EditorText($disabledRoot,$disabledOwner,52) -eq 'Текущий поисковик: search.example.org' }
    if ([ChromeRustQaWin32]::Address($disabledRoot,$disabledOwner) -ne ($base+'/one') -or (Completed '/one') -ne $oneBefore -or (Completed '/render-ready' 204) -ne $readyBefore) { throw 'Applying search provider navigated/reloaded the fixture.' }
    Pass-Step $step @{provider_requests_submitted=$false;view_unchanged=$true}

    $step='appearance stages opaque colors; invalid alpha and preview do not persist; cancel and apply'
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,50)
    Wait-Until $disabledRun 'native appearance editor and pinned actions' { [ChromeRustQaWin32]::Beta5EditorVisible($disabledRoot,$disabledOwner,69) -and [ChromeRustQaWin32]::Beta5EditorVisible($disabledRoot,$disabledOwner,63) -and [ChromeRustQaWin32]::Beta5EditorVisible($disabledRoot,$disabledOwner,64) }
    $original=(Read-Prefs).theme.colors.background
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,62)
    Wait-Until $disabledRun 'light preset stages RGB' { [ChromeRustQaWin32]::Beta5EditorText($disabledRoot,$disabledOwner,69) -eq '#F5F7FA' }
    [ChromeRustQaWin32]::SetBeta5EditorFixture($disabledRoot,$disabledOwner,69,'#F5F7FA00')
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,64)
    Wait-Until $disabledRun 'alpha rejected by native apply' { [ChromeRustQaWin32]::StatusVisible($disabledRoot,$disabledOwner) -and [ChromeRustQaWin32]::SecurityStatus($disabledRoot,$disabledOwner) -like 'Фон: Цвет должен иметь формат*' }
    if ((Read-Prefs).theme.colors.background -ne $original) { throw 'Invalid alpha persisted.' }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,62)
    Wait-Until $disabledRun 'valid preset restored' { [ChromeRustQaWin32]::Beta5EditorText($disabledRoot,$disabledOwner,69) -eq '#F5F7FA' }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,63)
    Wait-Until $disabledRun 'actual preview action' { [ChromeRustQaWin32]::StatusVisible($disabledRoot,$disabledOwner) -and [ChromeRustQaWin32]::SecurityStatus($disabledRoot,$disabledOwner) -like 'Предпросмотр: изменена только оболочка*' }
    if ((Read-Prefs).theme.colors.background -ne $original) { throw 'Preview unexpectedly persisted.' }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,65)
    Wait-Until $disabledRun 'cancel restores saved RGB in edit' { [ChromeRustQaWin32]::Beta5EditorText($disabledRoot,$disabledOwner,69) -eq $original }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,62)
    Wait-Until $disabledRun 'light preset for apply' { [ChromeRustQaWin32]::Beta5EditorText($disabledRoot,$disabledOwner,69) -eq '#F5F7FA' }
    [ChromeRustQaWin32]::ClickBeta5Editor($disabledRoot,$disabledOwner,64)
    Wait-Until $disabledRun 'theme apply persisted' { (Read-Prefs).theme.colors.background -eq '#F5F7FA' }
    if ([ChromeRustQaWin32]::Address($disabledRoot,$disabledOwner) -ne ($base+'/one') -or (Completed '/one') -ne $oneBefore -or (Completed '/render-ready' 204) -ne $readyBefore) { throw 'Appearance actions navigated/reloaded the fixture.' }
    Wait-Until $disabledRun 'theme action toast expired for idle capture' {![ChromeRustQaWin32]::StatusVisible($disabledRoot,$disabledOwner)}
    $appearanceScreenshot=Capture-View $disabledRun $disabledRoot $disabledOwner 'native-window-appearance.png' $true
    $appearanceWide=Capture-Wide $disabledRun $disabledRoot $disabledOwner 'native-window-appearance-wide.png' $true
    [ChromeRustQaWin32]::ToggleSettingsPanel($disabledRoot,$disabledOwner)
    Wait-Until $disabledRun 'closed settings for light browser capture' {-not [ChromeRustQaWin32]::SettingsPanelOpen($disabledRoot,$disabledOwner)}
    $lightBrowser=Capture-View $disabledRun $disabledRoot $disabledOwner 'native-window-browser-light.png' $false
    $lightWide=Capture-Wide $disabledRun $disabledRoot $disabledOwner 'native-window-browser-light-wide.png' $false
    Close-One $disabledRun
    Pass-Step $step @{visual_pixel_test=$false;verified_native_fields_and_persistence=$true;owned_hwnd_capture=$appearanceScreenshot;appearance_wide=$appearanceWide;light_browser=$lightBrowser;light_wide=$lightWide}

    $step='provider and applied solid appearance restored in actual restarted native controls'
    $styled=Start-Restored $false; $styledOwner=[uint32]$styled.Id; $styledRoot=[IntPtr]$styled.MainWindowHandle
    Open-Settings $styled $styledRoot $styledOwner
    [ChromeRustQaWin32]::ClickBeta5Editor($styledRoot,$styledOwner,49)
    Wait-Until $styled 'restored custom provider in native edit' { [ChromeRustQaWin32]::Beta5EditorVisible($styledRoot,$styledOwner,57) -and [ChromeRustQaWin32]::Beta5EditorText($styledRoot,$styledOwner,57) -eq 'https://search.example.org/find?q={query}' }
    [ChromeRustQaWin32]::ClickBeta5Editor($styledRoot,$styledOwner,50)
    Wait-Until $styled 'restored light color in native edit' { [ChromeRustQaWin32]::Beta5EditorVisible($styledRoot,$styledOwner,69) -and [ChromeRustQaWin32]::Beta5EditorText($styledRoot,$styledOwner,69) -eq '#F5F7FA' }
    # Final normal exit through the actual native custom caption close button.
    [ChromeRustQaWin32]::ClickCaption($styledRoot,$styledOwner,9,$false)
    if (!$styled.WaitForExit($TimeoutSeconds*1000)) { throw 'Owned native caption close did not exit normally.' }
    $styled.Refresh()
    if ($styled.ExitCode -ne 0) { throw "Owned native caption close exit code $($styled.ExitCode)." }
    if (!(Pref-Is $false) -or (Read-Prefs).search_provider.custom -ne 'https://search.example.org/find?q={query}' -or (Read-Prefs).theme.colors.background -ne '#F5F7FA') { throw 'Final native caption close lost local session or committed preferences.' }
    Pass-Step $step @{native_caption_close=$true;persisted_after_close=$true}
    [pscustomobject]@{status='PASS';steps=$steps.ToArray();note='Real opt-in/manual check must validate official channel, exact release metadata and checksum, including older published channels without offering downgrade. Network errors fail this gate. No release opened, installer downloaded or launched. Only fresh isolated profile.'}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $evidence -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{test=$step;result='FAIL';error=$_.Exception.Message})
    [pscustomobject]@{status='FAIL';steps=$steps.ToArray()}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $evidence -Encoding utf8
    throw
} finally {
    foreach ($proc in $restarted) {
        $proc.Refresh()
        if (!$proc.HasExited) {
            [void]$proc.CloseMainWindow()
            if (!$proc.WaitForExit(10000)) { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue }
        }
        $proc.Dispose()
    }
}
