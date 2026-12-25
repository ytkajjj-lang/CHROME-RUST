param(
    [Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,
    [Parameter(Mandatory=$true)]$Manifest,
    [Parameter(Mandatory=$true)][string]$RequestLog,
    [Parameter(Mandatory=$true)][string]$ProfileDirectory,
    [Parameter(Mandatory=$true)][string]$DownloadDirectory,
    [Parameter(Mandatory=$true)][string]$QaDirectory,
    [Parameter(Mandatory=$true)][string]$Exe,
    [int]$TimeoutSeconds=60
)
$ErrorActionPreference='Stop'
if ($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or
    $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $TimeoutSeconds -lt 30 -or $TimeoutSeconds -gt 120) {
    throw 'Privacy QA requires disposable hosted Windows CI and bounded timeout.'
}
$base=[string]$Manifest.base_url
if ($base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or $Manifest.start_url -ne ($base+'/one') -or $Manifest.privacy_fixture -ne 1) { throw 'Only the designated loopback privacy fixture is allowed.' }
$qa=(Resolve-Path -LiteralPath $QaDirectory).Path
if ((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or
    $qa -ne (Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa))) { throw 'Unexpected isolated privacy root.' }
foreach ($path in @($qa,$ProfileDirectory,$DownloadDirectory,$RequestLog)) {
    if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Reparse point in QA paths.' }
}
$profileA=(Resolve-Path -LiteralPath $ProfileDirectory).Path
$downloadsA=(Resolve-Path -LiteralPath $DownloadDirectory).Path
$log=(Resolve-Path -LiteralPath $RequestLog).Path
if ($profileA -ne (Join-Path $qa 'profile') -or $downloadsA -ne (Join-Path $qa 'downloads') -or $log -ne (Join-Path $qa 'requests.jsonl')) { throw 'Privacy fixture paths escaped isolated root.' }
$profileB=Join-Path $qa 'profile-b';$downloadsB=Join-Path $qa 'downloads-b'
if ((Test-Path -LiteralPath $profileB) -or (Test-Path -LiteralPath $downloadsB)) { throw 'Expected fresh adjacent QA profile B.' }
New-Item -ItemType Directory -Path $profileB,$downloadsB | Out-Null
$exePath=(Resolve-Path -LiteralPath $Exe).Path
if ((Split-Path -Leaf $exePath) -ne 'chrome-rust.exe') { throw 'Expected verified bundle bootstrap.' }
if (-not ('ChromeRustQaWin32' -as [type])) { Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs') }
$evidence=Join-Path $qa 'privacy-controls.json'
$steps=New-Object 'System.Collections.Generic.List[object]'
$runs=New-Object 'System.Collections.Generic.List[System.Diagnostics.Process]'
$step='setup'
$ownerA=[uint32]$Browser.Id;$rootA=[IntPtr]$Browser.MainWindowHandle
[ChromeRustQaWin32]::ValidateRoot($rootA,$ownerA)
$cacheOutcome='NOT_RUN';$devtoolsOutcome='NOT_RUN'
$cacheAcrossTabs='NOT_RUN';$cacheRestartA='NOT_RUN';$cacheRestartB='NOT_RUN'
function Record-Step([string]$Label,[string]$Result='PASS',[object]$Details=$null) {
    $steps.Add([pscustomobject]@{test=$Label;result=$Result;details=$Details})
    Write-Host "Privacy: $Result $Label"
}
function Requests([string]$Route,[int]$Status=200) {
    return @(Get-Content -LiteralPath $log | ForEach-Object { try { $_|ConvertFrom-Json -ErrorAction Stop } catch {} } | Where-Object {
        $_.route -eq $Route -and $_.method -eq 'GET' -and $_.status -eq $Status -and $_.completed -eq $true
    })
}
function Count-Requests([string]$Route,[int]$Status=200) { return @(Requests $Route $Status).Count }
function Wait-Until([System.Diagnostics.Process]$Process,[string]$Label,[scriptblock]$Predicate) {
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        $Process.Refresh()
        if ($Process.HasExited) { throw "Owned browser exited during $Label ($($Process.ExitCode))" }
        if (& $Predicate) { return }
        Start-Sleep -Milliseconds 125
    }
    throw "Timeout waiting for $Label"
}
function Navigate-Local([System.Diagnostics.Process]$Process,[IntPtr]$Window,[string]$Route,[string]$Ready,[int]$Status=200) {
    if ($Route -notmatch '^/(one|history-error|privacy-(set-[ab]|read-[ab]|cache-[1-7]))$' -or
        $Ready -notmatch '^/(render-ready|history-error-ready|privacy-(ready-[ab]|cache-ready-[1-7]))$') { throw 'Unexpected native privacy route.' }
    $procOwner=[uint32]$Process.Id
    $before=Count-Requests $Route $Status;$readyBefore=Count-Requests $Ready 204
    [ChromeRustQaWin32]::Navigate($Window,$procOwner,($base+$Route))
    Wait-Until $Process "local $Route and renderer receipt" {
        (Count-Requests $Route $Status) -gt $before -and (Count-Requests $Ready 204) -gt $readyBefore -and
            [ChromeRustQaWin32]::Address($Window,$procOwner) -eq ($base+$Route)
    }
}
function Cache-Counts {
    return [pscustomobject]@{
        asset=(Count-Requests '/privacy-cache-asset')
        font=(Count-Requests '/privacy-cache-font.woff')
        no_store=(Count-Requests '/privacy-no-store-asset')
    }
}
function Navigate-Cache([System.Diagnostics.Process]$Process,[IntPtr]$Window,[int]$Index) {
    if ($Index -notin @(1,2,3,4,5,6,7)) { throw 'Unexpected cache fixture index.' }
    $before=Cache-Counts
    Navigate-Local $Process $Window ('/privacy-cache-'+$Index) ('/privacy-cache-ready-'+$Index)
    # Ready is emitted only after both exact bodies and actual FontFace load,
    # document.fonts.ready and the original glyph's Canvas advance pass.
    Wait-Until $Process 'completed no-store resource wire receipt' { (Count-Requests '/privacy-no-store-asset') -gt $before.no_store }
    # Give fixture request logger time to finish writes after sending the
    # response body; count only successful completed GET receipts.
    Start-Sleep -Milliseconds 250
    $after=Cache-Counts
    $result=[pscustomobject]@{
        index=$Index; before=$before; after=$after
        asset_delta=($after.asset-$before.asset)
        font_delta=($after.font-$before.font)
        no_store_delta=($after.no_store-$before.no_store)
        actual_font_ready=$true; exact_rendered_font_advance=$true
    }
    if ($result.no_store_delta -ne 1 -or $result.asset_delta -notin @(0,1) -or $result.font_delta -notin @(0,1)) {
        throw 'Unexpected completed loopback cache/no-store wire request multiplicity.'
    }
    return $result
}
function Read-Marker([System.Diagnostics.Process]$Process,[IntPtr]$Window,[string]$Profile,[bool]$Expected) {
    if ($Profile -notin @('a','b')) { throw 'Unexpected fixture profile.' }
    $route='/privacy-read-'+$Profile;$before=Count-Requests $route
    Navigate-Local $Process $Window $route ('/privacy-ready-'+$Profile)
    $rows=@(Requests $route | Select-Object -Skip $before)
    if ($rows.Count -lt 1) { throw 'No completed local non-setting read receipt.' }
    foreach ($row in $rows) {
        if ($row.marker_present -isnot [bool] -or $row.marker_present -ne $Expected) { throw 'Synthetic marker presence did not match expected profile state.' }
    }
}
function Open-Privacy([System.Diagnostics.Process]$Process,[IntPtr]$Window) {
    $procOwner=[uint32]$Process.Id
    if (![ChromeRustQaWin32]::SettingsPanelOpen($Window,$procOwner)) { [ChromeRustQaWin32]::ToggleSettingsPanel($Window,$procOwner) }
    Wait-Until $Process 'owned Settings' { [ChromeRustQaWin32]::SettingsPanelOpen($Window,$procOwner) }
    [ChromeRustQaWin32]::OpenPrivacyCategory($Window,$procOwner)
    Wait-Until $Process 'exact privacy controls' { [ChromeRustQaWin32]::PrivacyCategoryReady($Window,$procOwner) }
}
function Close-Privacy([System.Diagnostics.Process]$Process,[IntPtr]$Window) {
    $procOwner=[uint32]$Process.Id
    if ([ChromeRustQaWin32]::SettingsPanelOpen($Window,$procOwner)) { [ChromeRustQaWin32]::ToggleSettingsPanel($Window,$procOwner) }
    Wait-Until $Process 'Settings closed' { ![ChromeRustQaWin32]::SettingsPanelOpen($Window,$procOwner) }
}
function Privacy-Action([System.Diagnostics.Process]$Process,[IntPtr]$Window,[string]$Kind,[bool]$Confirm) {
    $procOwner=[uint32]$Process.Id
    Open-Privacy $Process $Window
    $row=if($Kind -eq 'cookies'){94}else{95}
    Wait-Until $Process 'actual visible native privacy action' { [ChromeRustQaWin32]::RevealSettingsRow($Window,$procOwner,$row,$true) }
    [ChromeRustQaWin32]::PostPrivacyAction($Window,$procOwner,$Kind)
    Wait-Until $Process 'exact native consent dialog' { [ChromeRustQaWin32]::ConfirmOwnedPrivacy($Window,$procOwner,$Kind,$Confirm) }
    Wait-Until $Process 'consent dialog closed' { [ChromeRustQaWin32]::PrivacyModalClosed($Window,$procOwner) }
    if ($Confirm) {
        Wait-Until $Process 'actual CEF callback completion' {
            $text=[ChromeRustQaWin32]::SecurityStatus($Window,$procOwner)
            if(![ChromeRustQaWin32]::StatusVisible($Window,$procOwner)){return $false}
            if ($Kind -eq 'cookies') {
                # At least our synthetic cookie must have been deleted, and the
                # backing-store flush callback must be acknowledged.
                return $text -match '^CEF подтвердил удаление cookies текущего профиля \([1-9][0-9]*\) и завершение записи\. Открытые страницы могут создать их снова\.$'
            }
            return $text -eq 'CEF подтвердил завершение очистки HTTP-кэша текущего профиля.'
        }
    }
    Close-Privacy $Process $Window
}
function Close-One([System.Diagnostics.Process]$Process,[IntPtr]$Window) {
    [ChromeRustQaWin32]::ClosePrivacyHost($Window,[uint32]$Process.Id)
    if (!$Process.WaitForExit($TimeoutSeconds*1000)) { throw 'Owned privacy browser did not exit normally.' }
    $Process.Refresh()
    if ($Process.ExitCode -ne 0) { throw "Owned privacy process had nonzero exit: $($Process.ExitCode)." }
}
function Start-One([string]$Profile,[string]$Downloads,[bool]$Fresh) {
    if (!(($Profile -eq $profileA -and $Downloads -eq $downloadsA) -or ($Profile -eq $profileB -and $Downloads -eq $downloadsB))) { throw 'Unexpected browser profile path pair.' }
    foreach ($path in @($Profile,$Downloads)) {
        if ((Get-Item -LiteralPath $path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unexpected profile reparse point.' }
    }
    $before=Count-Requests '/one';$readyBefore=Count-Requests '/render-ready' 204
    $argv=@('--profile-dir',('"'+$Profile+'"'),'--download-dir',('"'+$Downloads+'"'))
    if ($Fresh) { $argv+=@('--start-url',($base+'/one')) }
    $proc=Start-Process -FilePath $exePath -ArgumentList $argv -WorkingDirectory (Split-Path -Parent $exePath) -PassThru
    $runs.Add($proc)
    $procOwner=[uint32]$proc.Id
    Wait-Until $proc 'isolated profile startup/restored One' {
        $newWindow=[IntPtr]$proc.MainWindowHandle
        if ($newWindow -eq [IntPtr]::Zero) { return $false }
        [ChromeRustQaWin32]::ValidateRoot($newWindow,$procOwner)
        (Count-Requests '/one') -gt $before -and (Count-Requests '/render-ready' 204) -gt $readyBefore -and
            [ChromeRustQaWin32]::Address($newWindow,$procOwner) -eq ($base+'/one')
    }
    return $proc
}
function Read-SessionA {
    $session=Get-Content -LiteralPath (Join-Path $profileA 'session.json') -Raw|ConvertFrom-Json
    if (@($session.tabs).Count -ne 1 -or $session.active -ne 0 -or $session.tabs[0].url -ne ($base+'/one') -or
        @($session.bookmarks).Count -ne 1 -or $session.bookmarks[0].url -ne ($base+'/one') -or $session.prefs.check_updates_on_start -ne $false -or
        $session.prefs.history_enabled -ne $false) { throw 'Privacy operations did not preserve isolated session/bookmark/opt-outs.' }
    if ((Get-Content -LiteralPath $downloadMarker -Raw) -ne 'owned privacy fixture') { throw 'Unrelated synthetic download marker changed.' }
}
try {
    $step='fresh A marker absent; own synthetic persistent marker set/read, unrelated bookmark and download marker created'
    [ChromeRustQaWin32]::ClickStateControl($rootA,$ownerA,17) # local /one bookmark
    $downloadMarker=Join-Path $downloadsA 'privacy-qa-preserve.txt'
    if (Test-Path -LiteralPath $downloadMarker) { throw 'Expected unused synthetic marker path.' }
    'owned privacy fixture'|Set-Content -LiteralPath $downloadMarker -NoNewline -Encoding ascii
    Read-Marker $Browser $rootA 'a' $false
    Navigate-Local $Browser $rootA '/privacy-set-a' '/privacy-ready-a'
    Read-Marker $Browser $rootA 'a' $true
    Record-Step $step 'PASS' @{marker_present=$true}

    $step='fresh independent B absent, then set/read persistent marker and normal close'
    $browserB=Start-One $profileB $downloadsB $true;$rootB=[IntPtr]$browserB.MainWindowHandle
    Read-Marker $browserB $rootB 'b' $false
    Navigate-Local $browserB $rootB '/privacy-set-b' '/privacy-ready-b'
    Read-Marker $browserB $rootB 'b' $true
    # Prime B independently, then prove A must fetch the same exact URLs anew.
    $primeB=Navigate-Cache $browserB $rootB 5
    if ($primeB.asset_delta -ne 1 -or $primeB.font_delta -ne 1) { throw 'Fresh independent profile B did not fetch its own asset and font.' }
    Navigate-Local $browserB $rootB '/one' '/render-ready'
    Close-One $browserB $rootB
    Record-Step $step 'PASS' @{marker_present=$true;fresh_independent_profile=$true;cache_prime=$primeB}

    $step='ordinary same-origin resource and font cache, independent profile A and no-store control'
    $prime=Navigate-Cache $Browser $rootA 1
    $warm=Navigate-Cache $Browser $rootA 2
    if ($prime.asset_delta -ne 1 -or $prime.font_delta -ne 1 -or $warm.asset_delta -ne 0 -or $warm.font_delta -ne 0) {
        throw 'Ordinary same-origin pre-clear cache hit/miss was not proven for asset and loaded font.'
    }
    Record-Step $step 'PASS' @{prime=$prime;warm=$warm;separate_profiles=$true}

    $step='same-origin cache reuse in a real second native tab, then close only that tab'
    [ChromeRustQaWin32]::ClickStatic($rootA,$ownerA,15)
    Wait-Until $Browser 'second native tab opened' {
        [ChromeRustQaWin32]::Address($rootA,$ownerA) -eq '' -and [ChromeRustQaWin32]::DynamicButtonCount($rootA,$ownerA) -eq 4
    }
    $second=Navigate-Cache $Browser $rootA 4
    $cacheAcrossTabs=if ($second.asset_delta -eq 0 -and $second.font_delta -eq 0) {'PASS'} else {'NOT_PROVEN'}
    Record-Step 'shared cache across separate native same-origin tabs' $cacheAcrossTabs $second
    # Use an existing exact fixture title/owned close helper, not a guessed HWND
    # or global input. The first tab's distinct prior address must survive.
    Navigate-Local $Browser $rootA '/one' '/render-ready'
    Wait-Until $Browser 'exact second tab title' { [ChromeRustQaWin32]::TitleCount($rootA,$ownerA,'Fixture One') -eq 1 }
    [ChromeRustQaWin32]::CloseFixtureTab($rootA,$ownerA,'Fixture One')
    Wait-Until $Browser 'original tab restored alone' {
        [ChromeRustQaWin32]::Address($rootA,$ownerA) -eq ($base+'/privacy-cache-2') -and [ChromeRustQaWin32]::DynamicButtonCount($rootA,$ownerA) -eq 2
    }
    Record-Step $step 'PASS' @{first_address_preserved=$true;remaining_tabs=1}

    $step='cache action only: require CEF completion, real wire misses and cookie marker still present'
    Privacy-Action $Browser $rootA 'cache' $true
    $after=Navigate-Cache $Browser $rootA 3
    Read-Marker $Browser $rootA 'a' $true
    if ($after.asset_delta -ne 1 -or $after.font_delta -ne 1) {
        throw 'Post-clear cache miss was not proven for asset and loaded font.'
    }
    $cacheOutcome='PASS'
    Record-Step $step 'PASS' @{callback=$true;cookie_marker_retained=$true;prime=$prime;warm=$warm;after=$after;note='Exact wire misses/hits with fresh document and loaded font; no-store fetched every time.'}

    $step='decline cookie consent leaves synthetic marker present'
    Privacy-Action $Browser $rootA 'cookies' $false
    Read-Marker $Browser $rootA 'a' $true
    Record-Step $step

    $step='explicit consent clears A marker after deletion-and-flush callback'
    Privacy-Action $Browser $rootA 'cookies' $true
    Read-Marker $Browser $rootA 'a' $false
    Record-Step $step 'PASS' @{marker_present=$false;flush_callback=$true}

    $step='committed HTTP origin diagnostic and neutral 404 diagnostic are distinct'
    Navigate-Local $Browser $rootA '/one' '/render-ready'
    Wait-Until $Browser 'successful navigation callback' { [ChromeRustQaWin32]::IdleStatusHidden($rootA,$ownerA) }
    Open-Privacy $Browser $rootA
    Wait-Until $Browser 'actual visible local connection diagnostic control' { [ChromeRustQaWin32]::RevealSettingsRow($rootA,$ownerA,93,$true) }
    [ChromeRustQaWin32]::PostPrivacyAction($rootA,$ownerA,'connection')
    Wait-Until $Browser 'exact fixture origin and plaintext HTTP diagnostic' { [ChromeRustQaWin32]::DismissConnectionDiagnostic($rootA,$ownerA,($base+'/one'),$false) }
    Wait-Until $Browser 'connection dialog closed' { [ChromeRustQaWin32]::PrivacyModalClosed($rootA,$ownerA) }
    Close-Privacy $Browser $rootA
    Navigate-Local $Browser $rootA '/history-error' '/history-error-ready' 404
    Wait-Until $Browser '404 renderer completion' { [ChromeRustQaWin32]::IdleStatusHidden($rootA,$ownerA) }
    Open-Privacy $Browser $rootA
    Wait-Until $Browser 'actual visible local connection diagnostic control' { [ChromeRustQaWin32]::RevealSettingsRow($rootA,$ownerA,93,$true) }
    [ChromeRustQaWin32]::PostPrivacyAction($rootA,$ownerA,'connection')
    Wait-Until $Browser 'exact neutral connection diagnostic' { [ChromeRustQaWin32]::DismissConnectionDiagnostic($rootA,$ownerA,($base+'/history-error'),$true) }
    Wait-Until $Browser 'neutral dialog closed' { [ChromeRustQaWin32]::PrivacyModalClosed($rootA,$ownerA) }
    Close-Privacy $Browser $rootA
    Record-Step $step 'PASS' @{plaintext_http=$true;verified_http_status=200;bounded_observed_load_interval=$true;failed_load_neutral=$true;trusted_https='NOT_RUN';pending_blob_security_diagnostic='NOT_RUN'}

    $step='ordinary local DevTools CEF association and shutdown while inspector remains open'
    Navigate-Local $Browser $rootA '/one' '/render-ready'
    Open-Privacy $Browser $rootA
    Wait-Until $Browser 'actual visible local DevTools control' { [ChromeRustQaWin32]::RevealSettingsRow($rootA,$ownerA,96,$true) }
    [ChromeRustQaWin32]::PostPrivacyAction($rootA,$ownerA,'devtools')
    # The app only publishes this status after the pinned UI-thread ShowDevTools
    # call returns HasDevTools and the dedicated InspectorLife registered the
    # exact opener's auxiliary browser. Mere request dispatch is not a pass.
    Wait-Until $Browser 'CEF confirmed actual associated local DevTools' { [ChromeRustQaWin32]::SecurityStatus($rootA,$ownerA) -eq 'CEF подтвердил локальный DevTools текущей вкладки.' -and [ChromeRustQaWin32]::StatusVisible($rootA,$ownerA) }
    $devtoolsOutcome='NOT_PROVEN';$end=(Get-Date).AddSeconds(2)
    while ((Get-Date) -lt $end) {
        $inspector=[ChromeRustQaWin32]::FindFixtureDevTools($rootA,$ownerA,($base+'/one'))
        if ($inspector -ne [IntPtr]::Zero) { $devtoolsOutcome='PASS';break }
        Start-Sleep -Milliseconds 125
    }
    Record-Step 'exact owned inspector native caption if identifiable' $devtoolsOutcome @{cef_association_confirmed=$true;local_native_caption_associated=($devtoolsOutcome -eq 'PASS');remote_endpoint_used=$false}
    # Deliberately do not dismiss the inspector. Its owner must be able to close
    # normally with the auxiliary browser live; CEF OnBeforeClose must drain
    # both lifetimes before CefShutdown. Nonzero exit is a hard regression.
    Close-One $Browser $rootA
    Record-Step $step 'PASS' @{cef_association_confirmed=$true;normal_exit_code=0;inspector_left_for_owner_shutdown=$true}
    Read-SessionA

    $step='real A restart does not recover marker; bookmark/session and download marker stay intact'
    $restartA=Start-One $profileA $downloadsA $false;$newRootA=[IntPtr]$restartA.MainWindowHandle
    Read-Marker $restartA $newRootA 'a' $false
    $cacheA=Navigate-Cache $restartA $newRootA 6
    $cacheRestartA=if ($cacheA.asset_delta -eq 0 -and $cacheA.font_delta -eq 0) {'PASS'} else {'NOT_PROVEN'}
    Record-Step 'cache reuse after normal profile A restart' $cacheRestartA $cacheA
    Navigate-Local $restartA $newRootA '/one' '/render-ready'
    Close-One $restartA $newRootA
    Read-SessionA
    Record-Step $step 'PASS' @{marker_present=$false;bookmark_session_download_marker_and_history_optout_preserved=$true}

    $step='real B restart still sends its own marker; A operation did not clear B'
    $restartB=Start-One $profileB $downloadsB $false;$newRootB=[IntPtr]$restartB.MainWindowHandle
    Read-Marker $restartB $newRootB 'b' $true
    $cacheB=Navigate-Cache $restartB $newRootB 7
    $cacheRestartB=if ($cacheB.asset_delta -eq 0 -and $cacheB.font_delta -eq 0) {'PASS'} else {'NOT_PROVEN'}
    Record-Step 'profile B cache after profile A clear and normal B restart' $cacheRestartB $cacheB
    Navigate-Local $restartB $newRootB '/one' '/render-ready'
    Close-One $restartB $newRootB
    Record-Step $step 'PASS' @{marker_present=$true;profile_isolation=$true}
    [pscustomobject]@{status='PASS';required='cookie deletion/flush, restart isolation, distinct profile cache prime, loaded font/asset same-origin hit then post-clear miss, no-store each fresh document, separate cache callback, HTTP/neutral diagnostics, CEF DevTools association and normal owner shutdown';cache_wire=$cacheOutcome;optional_cache_wire=$cacheOutcome;cache_across_tabs=$cacheAcrossTabs;cache_restart_a=$cacheRestartA;cache_restart_b=$cacheRestartB;optional_devtools_association=$devtoolsOutcome;steps=$steps.ToArray();note='Only local synthetic marker presence is recorded. NOT_PROVEN means no claim of cross-tab/restart cache reuse or native inspector window association. No user profile, external URL, remote debugger or cookie values.'}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $evidence -Encoding utf8
} catch {
    $steps.Add([pscustomobject]@{test=$step;result='FAIL';error=$_.Exception.Message})
    [pscustomobject]@{status='FAIL';cache_wire=$cacheOutcome;optional_cache_wire=$cacheOutcome;cache_across_tabs=$cacheAcrossTabs;cache_restart_a=$cacheRestartA;cache_restart_b=$cacheRestartB;optional_devtools_association=$devtoolsOutcome;steps=$steps.ToArray()}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $evidence -Encoding utf8
    throw
} finally {
    foreach ($proc in $runs) {
        $proc.Refresh()
        if (!$proc.HasExited) {
            [void]$proc.CloseMainWindow()
            if (!$proc.WaitForExit(10000)) { Stop-Process -InputObject $proc -Force -ErrorAction SilentlyContinue }
        }
        $proc.Dispose()
    }
}
