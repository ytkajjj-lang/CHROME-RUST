param(
    [Parameter(Mandatory=$true)][string]$Zip,
    [Parameter(Mandatory=$true)][ValidatePattern('^[0-9a-f]{64}$')][string]$ExpectedSha256,
    [Parameter(Mandatory=$true)][ValidateSet('0.1.0-beta.2','0.1.0-beta.3','0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7')][string]$Version,
    [Parameter(Mandatory=$true)][string]$Work,
    [Parameter(Mandatory=$true)][string]$Output,
    [ValidateSet('x64','x86')][string]$Architecture = 'x64'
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
$cefVersion = '158.0.7+g8900448+chromium-158.0.8127.108'
if ($Architecture -eq 'x86') {
    $expectedArchiveName = "cef_binary_${cefVersion}_windows32_minimal.tar.bz2"
    $expectedArchiveSize = 159212571
    $expectedArchiveSha1 = '4f98021859fadd4f649e563e9779fb674981ed65'
    $expectedArchiveSha256 = '490853c442a2008a9e88c33ea05fbfa55d716a54254f2b526e3371961b65adcb'
    $rustTarget = 'i686-pc-windows-msvc'
    $peMachine = 0x014c
    $peMagic = 0x010b
    $expectedCount = 236
} else {
    $expectedArchiveName = "cef_binary_${cefVersion}_windows64_minimal.tar.bz2"
    $expectedArchiveSize = 181219954
    $expectedArchiveSha1 = '2b5634cb982bdac9463a161e009240fcb2601726'
    $expectedArchiveSha256 = '023833365c59078555fc083642083dfdd047213bc91f2fbf54074089bfc3e9af'
    $rustTarget = 'x86_64-pc-windows-msvc'
    $peMachine = 0x8664
    $peMagic = 0x020b
    $expectedCount = 237
}
if ($manifest.cef_version -ne $cefVersion -or
    $manifest.cef_archive.name -ne $expectedArchiveName -or
    $manifest.cef_archive.bytes -ne $expectedArchiveSize -or
    $manifest.cef_archive.sha1 -ne $expectedArchiveSha1 -or
    $manifest.cef_archive.sha256 -ne $expectedArchiveSha256) {
    throw 'Unexpected pinned CEF runtime architecture/metadata.'
}
# Historical verified x64 ZIPs predate these two fields. New x86 ZIPs must
# explicitly identify their architecture, and all binaries are inspected below.
if ($Architecture -eq 'x86' -or $manifest.PSObject.Properties['architecture'] -or
    $manifest.PSObject.Properties['rust_target']) {
    if ($manifest.architecture -ne $Architecture -or $manifest.rust_target -ne $rustTarget) {
        throw 'Bundle architecture manifest does not match the requested installer.'
    }
}
function Assert-PeArchitecture([string]$Path) {
    $reader = [IO.BinaryReader]::new([IO.File]::OpenRead($Path))
    try {
        $stream = $reader.BaseStream
        if ($stream.Length -lt 64 -or $reader.ReadUInt16() -ne 0x5A4D) { throw "Invalid PE DOS header: $Path" }
        $null = $stream.Seek(0x3c,[IO.SeekOrigin]::Begin)
        $pe = [long]$reader.ReadUInt32()
        if ($pe -lt 64 -or $pe -gt $stream.Length - 26) { throw "Invalid PE offset: $Path" }
        $null = $stream.Seek($pe,[IO.SeekOrigin]::Begin)
        if ($reader.ReadUInt32() -ne 0x4550 -or $reader.ReadUInt16() -ne $peMachine) {
            throw "Wrong PE machine for $Architecture ($Path)"
        }
        $sections = $reader.ReadUInt16()
        $null = $stream.Seek($pe + 20,[IO.SeekOrigin]::Begin)
        $optionalSize = $reader.ReadUInt16()
        $flags = $reader.ReadUInt16()
        $minimum = if ($Architecture -eq 'x86') { 96 } else { 112 }
        $isDll = [IO.Path]::GetExtension($Path) -ieq '.dll'
        if ($sections -lt 1 -or $sections -gt 96 -or $optionalSize -lt $minimum -or
            ($pe + 24 + $optionalSize + 40 * $sections) -gt $stream.Length -or
            ($flags -band 2) -eq 0 -or [bool]($flags -band 0x2000) -ne $isDll -or
            $reader.ReadUInt16() -ne $peMagic) {
            throw "Invalid PE header/type for $Architecture ($Path)"
        }
    } finally { $reader.Dispose() }
}
$entries = @($manifest.files.PSObject.Properties)
$critical = @('chrome-rust.exe','chrome-rust.dll','libcef.dll','chrome_elf.dll','icudtl.dat','resources.pak','v8_context_snapshot.bin','LICENSE-CEF.txt','LICENSE-CHROME-RUST.txt','CREDITS.html','locales/en-US.pak','locales/ru.pak')
if ($Architecture -eq 'x64') { $critical += 'dxcompiler.dll' }
$brandIcon = $null
if ($Version -in @('0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7')) {
    $critical += @('brand.ico', 'LICENSE-CEF-RS-MIT.txt')
    $expectedCount += 2
    $brandIcon = Join-Path (Split-Path -Parent $PSScriptRoot) 'src/window/brand.ico'
    if (!(Test-Path -LiteralPath $brandIcon -PathType Leaf)) { throw 'Missing versioned host-owned brand.ico.' }
}
if ($manifest.PSObject.Properties['app_version'] -and $manifest.app_version -ne $Version) {
    throw 'Bundle application version does not match the requested installer.'
}
if ($Version -in @('0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7') -and $manifest.app_version -ne $Version) {
    throw 'Beta.4 bundle must identify its application version.'
}
if ($Architecture -eq 'x86' -and 'dxcompiler.dll' -in $entries.Name) { throw 'Unexpected dxcompiler.dll in x86 payload.' }
if ($entries.Count -ne $expectedCount -or @($critical | Where-Object { $_ -notin $entries.Name }).Count -ne 0) {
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
    if ($relative -match '\.(exe|dll)$') { Assert-PeArchitecture $path }
}
if ($Version -in @('0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7') -and
    (Get-FileHash -LiteralPath (Join-Path $payload 'LICENSE-CEF-RS-MIT.txt') -Algorithm SHA256).Hash -ne
    '968a067d2458015543add393bbde51ef3f330ea122cf7b3380ea62e5a8945aee') {
    throw 'Missing or altered upstream CEF-rs MIT license.'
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
if ($Architecture -eq 'x86') {
    $shortcut += ' (x86)'
    $versionFolder += '-x86'
}
$native = "0.1.0." + $Version.Split('.')[-1]
$setupBase = "Chrome-Rust-CEF-$Version-Setup-$Architecture"
$defines = @("/DPayloadDir=$payload", "/DOutputFolder=$outputFull",
    "/DProductVersion=$Version", "/DVersionFolder=$versionFolder",
    "/DShortcutName=$shortcut", "/DNativeVersion=$native", "/DOutputName=$setupBase",
    "/DTargetArch=$Architecture")
if ($brandIcon) {
    $brandPayload = Join-Path $payload 'brand.ico'
    if ((Get-FileHash -LiteralPath $brandIcon -Algorithm SHA256).Hash -ne
        (Get-FileHash -LiteralPath $brandPayload -Algorithm SHA256).Hash) {
        throw 'Repo brand icon differs from the verified bundled icon.'
    }
    $defines += "/DBrandIcon=$brandIcon"
}
if ($Architecture -eq 'x86') { $defines += "/DSetupAppId=ChromeRust.CEF.$Version.x86" }
elseif ($Version -ne '0.1.0-beta.2') { $defines += "/DSetupAppId=ChromeRust.CEF.$Version" }
& $iscc @defines $iss
if ($LASTEXITCODE -ne 0) { throw 'Installer compilation failed.' }
$setupName = "$setupBase.exe"
$setup = Join-Path $outputFull $setupName
if (!(Test-Path -LiteralPath $setup -PathType Leaf)) { throw 'Expected installer EXE absent.' }
$digest = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $outputFull $(if ($Version -in @('0.1.0-beta.4','0.1.0-beta.5','0.1.0-beta.6','0.1.0-beta.7')) {"SHA256-Setup-$Architecture.txt"} else {'SHA256-Setup.txt'})), "$digest  $setupName`n", [Text.Encoding]::ASCII)
Write-Host "Built installer EXE: $setup; SHA256: $digest. Real install/launch/uninstall verification still required."
