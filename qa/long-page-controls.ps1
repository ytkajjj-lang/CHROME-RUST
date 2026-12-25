param([Parameter(Mandatory=$true)][System.Diagnostics.Process]$Browser,[Parameter(Mandatory=$true)]$Manifest,[Parameter(Mandatory=$true)][string]$RequestLog,[Parameter(Mandatory=$true)][string]$QaDirectory,[int]$TimeoutSeconds=45)
$ErrorActionPreference='Stop'
if($env:OS -ne 'Windows_NT' -or $env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted'){throw 'Long-page UIA phase requires disposable hosted Windows CI.'}
if($TimeoutSeconds -lt 5 -or $TimeoutSeconds -gt 120){throw 'Invalid timeout.'}
$base=[string]$Manifest.base_url
if($base -notmatch '^http://127\.0\.0\.1:[0-9]+$' -or $Manifest.long_page.a -ne "$base/long-page-a" -or $Manifest.long_page.b -ne "$base/long-page-b" -or $Manifest.long_page.event -ne '/long-page-state'){throw 'Unexpected local fixture manifest.'}
$qa=(Resolve-Path -LiteralPath $QaDirectory).Path
if((Split-Path -Leaf $qa) -notmatch '^ChromeRust-QA-[a-f0-9]{32}$' -or $qa -ne (Join-Path ([IO.Path]::GetTempPath()) (Split-Path -Leaf $qa)) -or ((Get-Item -LiteralPath $qa -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)){throw 'Expected isolated QA directory.'}
if(-not ('ChromeRustQaWin32' -as [type])){Add-Type -Path (Join-Path $PSScriptRoot 'OwnedWin32.cs')}
Add-Type -Path (Join-Path $PSScriptRoot 'LongPageWin32.cs')
$Browser.Refresh();$root=[IntPtr]$Browser.MainWindowHandle;$owner=[uint32]$Browser.Id
[ChromeRustQaWin32]::ValidateRoot($root,$owner)
$steps=[Collections.Generic.List[object]]::new();$result=Join-Path $qa 'long-page-controls.json';$step='setup'
function Rows { try { @(Get-Content -LiteralPath $RequestLog -ErrorAction Stop | ForEach-Object {try{$_|ConvertFrom-Json -ErrorAction Stop}catch{}}) } catch { @() } }
function Wait-Until([string]$Label,[scriptblock]$Predicate){
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds);$last=''
    do {$Browser.Refresh();if($Browser.HasExited){throw "Browser exited: $Label"};try{if(& $Predicate){return}}catch{$last=$_.Exception.Message};Start-Sleep -Milliseconds 150}while((Get-Date) -lt $deadline)
    throw "Timeout $Label. $last"
}
function Capture([string]$Which,$Previous,[bool]$Marked,[bool]$Address,[bool]$Panel){
    # Fence the action with the newest receipt already available when this
    # check starts, so a pre-minimize/pre-switch frame cannot satisfy it.
    $floor=0
    if($Previous){$floor=$Previous.seq}
    $seen=Rows | Where-Object {$_.route -eq '/long-page-state' -and $_.status -eq 204 -and $_.completed -eq $true -and $_.which -eq $Which} | Sort-Object seq -Descending | Select-Object -First 1
    if($seen){$floor=[Math]::Max([long]$floor,[long]$seen.seq)}
    $deadline=(Get-Date).AddSeconds($TimeoutSeconds);$last=''
    do {
        $Browser.Refresh();if($Browser.HasExited){throw "Browser exited: $step"}
        try {
            $pane=[ChromeRustQaLongPage]::Pane($root,$owner)
            if([ChromeRustQaLongPage]::PanelVisible($root,$owner) -ne $Panel){throw 'Panel visibility mismatch.'}
            if([ChromeRustQaLongPage]::AddressVisible($root,$owner) -ne $Address){throw 'Address visibility mismatch.'}
            if($Address -and [ChromeRustQaWin32]::Address($root,$owner) -ne "$base/long-page-$Which"){throw 'Active address mismatch.'}
            $r=Rows | Where-Object {$_.route -eq '/long-page-state' -and $_.status -eq 204 -and $_.completed -eq $true -and $_.which -eq $Which -and $_.page_id -match '^[a-f0-9]{32}$'} | Sort-Object seq -Descending | Select-Object -First 1
            if(!$r -or $r.seq -le $floor){throw 'No new renderer state receipt after action fence.'}
            if($Previous -and ($r.page_id -ne $Previous.page_id -or $pane[0] -ne $Previous.container)){throw 'Expected new receipt from exact previous document and container.'}
            if([Math]::Abs([long]$r.width-$pane[1]) -gt 4 -or [Math]::Abs([long]$r.height-$pane[2]) -gt 4){throw "Renderer/native viewport mismatch: $($r.width)x$($r.height) vs $($pane[1])x$($pane[2])"}
            if($Marked){
                $expected=if($Which -eq 'a'){7840}else{10640}
                if($r.mark -ne 'set' -or !$r.trusted -or [Math]::Abs([long]$r.scroll-$expected) -gt 32){throw "Trusted fixture scroll or form state missing (seq=$($r.seq), scroll=$($r.scroll), expected=$expected, mark=$($r.mark), trusted=$($r.trusted), viewport=$($r.width)x$($r.height))."}
                if($Previous -and $Previous.mark -eq 'set' -and [Math]::Abs([long]$r.scroll-$Previous.scroll) -gt 4){throw 'Previously entered scroll position changed.'}
            }elseif($r.mark -ne 'empty'){throw 'Expected empty fresh fixture form.'}
            $proof=[pscustomobject]@{test=$step;which=$Which;page_id=$r.page_id;seq=[long]$r.seq;mark=$r.mark;scroll=[long]$r.scroll;container=$pane[0];width=$pane[1];height=$pane[2];root_width=$pane[3];root_height=$pane[4];panel=$Panel;address=$Address}
            $steps.Add($proof);Write-Host "LongPage PASS $step $($pane[1])x$($pane[2]) seq=$($r.seq)";return $proof
        } catch {$last=$_.Exception.Message}
        Start-Sleep -Milliseconds 200
    }while((Get-Date) -lt $deadline)
    throw "Timeout $step. $last"
}
function Mark([string]$Which){
    $exe=Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe';$helper=Join-Path $PSScriptRoot 'InvokeLongFixture.ps1';$out=Join-Path $qa "long-$Which-uia.stdout.log";$err=Join-Path $qa "long-$Which-uia.stderr.log"
    if((Test-Path -LiteralPath $out) -or (Test-Path -LiteralPath $err)){throw 'Unexpected existing UIA logs.'}
    $p=Start-Process -FilePath $exe -ArgumentList @('-NoProfile','-NonInteractive','-STA','-File',('"'+$helper+'"'),'-RootHandle',([string]$root.ToInt64()),'-OwnerPid',([string]$owner),'-Which',$Which) -NoNewWindow -RedirectStandardOutput $out -RedirectStandardError $err -PassThru
    try {
        if (!$p.WaitForExit(35000)) {
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
            $null=$p.WaitForExit(3000)
            throw 'Owned fixture UIA timed out.'
        }
        if ($p.ExitCode -ne 0) { throw "Owned fixture UIA failed ($($p.ExitCode)); see isolated logs." }
    } finally {
        foreach ($path in @($out,$err)) {
            try {
                if (Test-Path -LiteralPath $path -PathType Leaf) {
                    Write-Host "LongPage $([IO.Path]::GetFileName($path)):"
                    Get-Content -LiteralPath $path -TotalCount 30 | ForEach-Object { Write-Host $_.Substring(0,[Math]::Min(1024,$_.Length)) }
                }
            } catch { Write-Host 'Unable to read isolated helper diagnostics.' }
        }
        $p.Dispose()
    }
}
try {
    $step='first long document';[ChromeRustQaWin32]::Navigate($root,$owner,"$base/long-page-a");$a=Capture 'a' $null $false $true $false
    $step='first real form/scroll';Mark 'a';$a=Capture 'a' $a $true $true $false
    $step='second long document';[ChromeRustQaWin32]::ClickStatic($root,$owner,15);Wait-Until 'new address' {[ChromeRustQaWin32]::Address($root,$owner) -eq ''};[ChromeRustQaWin32]::Navigate($root,$owner,"$base/long-page-b");$b=Capture 'b' $null $false $true $false
    if($a.container -eq $b.container -or $a.page_id -eq $b.page_id){throw 'Expected two independent live documents.'}
    $step='second real form/scroll';Mark 'b';$b=Capture 'b' $b $true $true $false
    $step='switch first with unchanged form/scroll';[ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture Long A');$a=Capture 'a' $a $true $true $false
    foreach($compact in @($true,$false)){
        $step="resize compact=$compact";[ChromeRustQaLongPage]::Size($root,$owner,$compact);$old=$a;$a=Capture 'a' $a $true $true $false
        if($a.width -eq $old.width -and $a.height -eq $old.height){throw 'Expected actual viewport size change.'}
        foreach($panel in @(19,41)){
            $closed=$a;$step="open panel $panel compact=$compact";[ChromeRustQaLongPage]::TogglePanel($root,$owner,$panel);$a=Capture 'a' $a $true $true $true
            if($a.width -ge $closed.width-50 -or $a.root_width -ne $closed.root_width){throw 'Panel did not shrink only the page viewport.'}
            $step="close panel $panel compact=$compact";[ChromeRustQaLongPage]::TogglePanel($root,$owner,$panel);$a=Capture 'a' $a $true $true $false
            if($a.width -ne $closed.width -or $a.height -ne $closed.height){throw 'Closed panel did not restore exact viewport.'}
        }
    }
    $normal=$a;$step='native F11 fullscreen';[ChromeRustQaLongPage]::F11($root,$owner);$a=Capture 'a' $a $true $false $false
    if($a.width -ne $a.root_width -or $a.height -ne $a.root_height){throw 'Fullscreen viewport does not fill window.'}
    $step='native F11 restore';[ChromeRustQaLongPage]::F11($root,$owner);$a=Capture 'a' $a $true $true $false
    if($a.width -ne $normal.width -or $a.height -ne $normal.height){throw 'Fullscreen restore did not restore viewport.'}
    $step='minimize and restore';$retained=[Collections.Generic.List[object]]::new()
    [ChromeRustQaLongPage]::Minimize($root,$owner)
    try {
        Wait-Until 'minimized' {[ChromeRustQaLongPage]::Minimized($root,$owner)}
        # Sample the exact previously visible native CEF viewport throughout
        # the same interval. A 14x14 iconic window must not become page geometry.
        for($i=0;$i -lt 4;$i++){
            Start-Sleep -Milliseconds 125
            $sample=[ChromeRustQaLongPage]::RetainedWhileMinimized($root,$owner,$a.container)
            $retained.Add([pscustomobject]@{container=$sample[0];width=$sample[1];height=$sample[2];child_width=$sample[3];child_height=$sample[4]})
            if($sample[1] -ne $a.width -or $sample[2] -ne $a.height -or $sample[3] -ne $a.width -or $sample[4] -ne $a.height){throw "Minimized CEF viewport collapsed from $($a.width)x$($a.height) to $($sample[1])x$($sample[2]), child $($sample[3])x$($sample[4])."}
        }
    } finally {
        [ChromeRustQaLongPage]::Restore($root,$owner)
        $steps.Add([pscustomobject]@{test='native minimized viewport observations';expected_width=$a.width;expected_height=$a.height;samples=$retained.ToArray()})
    }
    Wait-Until 'restored' {-not [ChromeRustQaLongPage]::Minimized($root,$owner)};$a=Capture 'a' $a $true $true $false
    $step='return second document';[ChromeRustQaWin32]::SelectTab($root,$owner,'Fixture Long B');$b=Capture 'b' $b $true $true $false
    foreach($which in @('a','b')){if(@(Rows|Where-Object {$_.route -eq "/long-page-$which" -and $_.method -eq 'GET' -and $_.status -eq 200 -and $_.completed -eq $true}).Count -ne 1){throw 'Unexpected document reload.'}}
    $step='close second and return first';[ChromeRustQaWin32]::CloseFixtureTab($root,$owner,'Fixture Long B');$a=Capture 'a' $a $true $true $false
    $step='restore original fixture for normal close';$before=@(Rows|Where-Object {$_.route -eq '/render-ready' -and $_.completed -eq $true}).Count;[ChromeRustQaWin32]::Navigate($root,$owner,"$base/one")
    Wait-Until $step {([ChromeRustQaWin32]::Address($root,$owner) -eq "$base/one") -and @((Rows)|Where-Object {$_.route -eq '/render-ready' -and $_.status -eq 204 -and $_.completed -eq $true}).Count -gt $before -and [ChromeRustQaWin32]::TitleCount($root,$owner,'Fixture One') -eq 1}
    [pscustomobject]@{status='PASS';steps=$steps.ToArray();note='Two actual owned CEF documents; control/viewport/state proof, not pixel or GPU performance. Smoke must additionally complete normal exit and persistence.'}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $result -Encoding utf8
}catch{[pscustomobject]@{status='FAIL';failed_step=$step;error=$_.Exception.Message;steps=$steps.ToArray()}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $result -Encoding utf8;throw}
