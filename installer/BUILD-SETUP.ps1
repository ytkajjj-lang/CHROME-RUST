param(
    [Parameter(Mandatory=$true)][string]$Work,
    [Parameter(Mandatory=$true)][string]$Output
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Windows with installed Inno Setup 6.7.1 required.' }
$zipName = 'Chrome-Rust-CEF-0.1.0-beta.2-windows-x64.zip'
$releaseUrl = "https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.2/$zipName"
$expected = '8e3faa2feb7412a287fb79c6d22c6f63a766036eab15f2372a7f4bacc0ee4fc7'
$workFull = [IO.Path]::GetFullPath($Work)
$outputFull = [IO.Path]::GetFullPath($Output)
if ((Test-Path -LiteralPath $workFull) -or (Test-Path -LiteralPath $outputFull)) {
    throw 'Use new build and output directories. Existing files are not changed.'
}
New-Item -ItemType Directory -Path $workFull,$outputFull | Out-Null
$zip = Join-Path $workFull $zipName
$payload = Join-Path $workFull 'verified-payload'
Invoke-WebRequest -Uri $releaseUrl -OutFile $zip -TimeoutSec 300
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $expected) {
    throw 'Published beta.2 source ZIP hash mismatch; no installer compiled.'
}
Expand-Archive -LiteralPath $zip -DestinationPath $payload
$manifest = Get-Content -LiteralPath (Join-Path $payload 'SHA256SUMS.json') -Raw | ConvertFrom-Json
if ($manifest.cef_version -ne '158.0.7+g8900448+chromium-158.0.8127.108' -or
    $manifest.cef_archive.sha256 -ne '023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af') {
    throw 'Unexpected pinned CEF runtime metadata.'
}
$entries = @($manifest.files.PSObject.Properties)
$critical = @('chrome-rust.exe','chrome-rust.dll','libcef.dll','chrome_elf.dll','icudtl.dat','resources.pak','v8_context_snapshot.bin','LICENSE-CEF.txt','LICENSE-CHROME-RUST.txt','CREDITS.html','locales/en-US.pak','locales/ru.pak')
if ($entries.Count -ne 237 -or @($critical | Where-Object { $_ -notin $entries.Name }).Count -ne 0) {
    throw 'Missing expected release runtime components.'
}
$prefix = [IO.Path]::GetFullPath($payload).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
foreach ($entry in $entries) {
    $relative = $entry.Name
    if ([IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or $relative -match '(^|/)\.\.(/|$)|:') { throw 'Unsafe manifest path.' }
    $path = [IO.Path]::GetFullPath((Join-Path $payload $relative))
    if (!$path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'Manifest escaped payload.' }
    $file = Get-Item -LiteralPath $path
    if ($file.PSIsContainer -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $file.Length -ne $entry.Value.bytes -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $entry.Value.sha256) {
        throw "Payload hash mismatch: $relative"
    }
}
$actual = @(Get-ChildItem -LiteralPath $payload -Recurse -File -Force | ForEach-Object {
    $_.FullName.Substring($prefix.Length).Replace('\','/')
})
$expectedPaths = @($entries.Name) + 'SHA256SUMS.json'
if (@(Compare-Object @($expectedPaths|Sort-Object) @($actual|Sort-Object)).Count -ne 0) {
    throw 'Payload files differ from original verified package manifest.'
}
$iscc = Join-Path "${env:ProgramFiles(x86)}" 'Inno Setup 6/ISCC.exe'
if (!(Test-Path -LiteralPath $iscc -PathType Leaf)) {
    $iscc = (Get-Command ISCC.exe -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
}
# ISCC's PE version resource may be zero; trust the actual compiler's own
# read-only help/banner version, not a version guessed from the file resource.
$banner = (& $iscc '/?' 2>&1 | Out-String)
$versionMatch = [regex]::Match($banner, '(?im)\bInno Setup\s+6\.7\.1\b')
if (!$versionMatch.Success) {
    Write-Host $banner
    throw 'Expected preinstalled Inno Setup 6.7.1 compiler banner; no substitute tool installed.'
}
$version = '6.7.1'
Write-Host "Preinstalled Inno Setup: $version; verified portable payload: $($entries.Count) files"
$iss = Join-Path $PSScriptRoot 'ChromeRust.iss'
& $iscc "/DPayloadDir=$payload" "/DOutputFolder=$outputFull" $iss
if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed.' }
$setupName = 'Chrome-Rust-CEF-0.1.0-beta.2-Setup-x64.exe'
$setup = Join-Path $outputFull $setupName
if (!(Test-Path -LiteralPath $setup -PathType Leaf)) { throw 'Expected installer EXE absent.' }
$digest = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $outputFull 'SHA256-Setup.txt'), "$digest  $setupName`n", [Text.Encoding]::ASCII)
Write-Host "Built installer EXE: $setup; SHA256: $digest. Real install/launch/uninstall verification still required."
