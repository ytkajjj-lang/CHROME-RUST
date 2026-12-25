param(
    [Parameter(Mandatory=$true)][string]$Zip,
    [Parameter(Mandatory=$true)][ValidatePattern('^[0-9a-f]{64}$')][string]$ExpectedSha256,
    [Parameter(Mandatory=$true)][ValidateSet('0.1.0-beta.2','0.1.0-beta.3')][string]$Version,
    [Parameter(Mandatory=$true)][string]$Work,
    [Parameter(Mandatory=$true)][string]$Output
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Windows with installed Inno Setup 6.7.1 required.' }
$zip = (Resolve-Path -LiteralPath $Zip).Path
$expected = $ExpectedSha256
$workFull = [IO.Path]::GetFullPath($Work)
$outputFull = [IO.Path]::GetFullPath($Output)
if ((Test-Path -LiteralPath $workFull) -or (Test-Path -LiteralPath $outputFull)) {
    throw 'Use new build and output directories. Existing files are not changed.'
}
New-Item -ItemType Directory -Path $workFull,$outputFull | Out-Null
$payload = Join-Path $workFull 'verified-payload'
if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $expected) {
    throw 'Verified source ZIP hash mismatch; no installer compiled.'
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
# ISCC's Windows file version resource may be zero; the exact compiler
# version is enforced by the official ISPP Ver macro in ChromeRust.iss.
# ISCC prints the actual compiler engine version during compilation.
Write-Host "Preinstalled Inno Setup path: $iscc; verified portable payload: $($entries.Count) files"
$iss = Join-Path $PSScriptRoot 'ChromeRust.iss'
$versionFolder = $Version.Substring(6)
$shortcut = "Chrome-Rust $versionFolder"
$native = "0.1.0." + $Version.Split('.')[-1]
$setupBase = "Chrome-Rust-CEF-$Version-Setup-x64"
$defines = @("/DPayloadDir=$payload", "/DOutputFolder=$outputFull",
    "/DProductVersion=$Version", "/DVersionFolder=$versionFolder",
    "/DShortcutName=$shortcut", "/DNativeVersion=$native", "/DOutputName=$setupBase")
if ($Version -ne '0.1.0-beta.2') { $defines += "/DSetupAppId=ChromeRust.CEF.$Version" }
& $iscc @defines $iss
if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed.' }
$setupName = "$setupBase.exe"
$setup = Join-Path $outputFull $setupName
if (!(Test-Path -LiteralPath $setup -PathType Leaf)) { throw 'Expected installer EXE absent.' }
$digest = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $outputFull 'SHA256-Setup.txt'), "$digest  $setupName`n", [Text.Encoding]::ASCII)
Write-Host "Built installer EXE: $setup; SHA256: $digest. Real install/launch/uninstall verification still required."
