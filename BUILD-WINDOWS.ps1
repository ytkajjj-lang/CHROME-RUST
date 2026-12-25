param(
    [string]$CefCache = (Join-Path $PSScriptRoot '.cef-cache'),
    [string]$Archive,
    [string]$Output,
    [string]$Python = 'python',
    [ValidateSet('x64','x86')][string]$Architecture = 'x64'
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Build requires an installed x64 Windows MSVC host and SDK.' }
$rustTarget = if ($Architecture -eq 'x86') { 'i686-pc-windows-msvc' } else { 'x86_64-pc-windows-msvc' }
if ([string]::IsNullOrWhiteSpace($Output)) { $Output = Join-Path $PSScriptRoot "dist/Chrome-Rust-windows-$Architecture" }
if ($Architecture -eq 'x86' -and $env:VSCMD_ARG_TGT_ARCH -ne 'x86') {
    throw 'x86 build requires x86-target Visual Studio Developer PowerShell (x64 host, x86 target).'
}
if ($Architecture -eq 'x64' -and $env:VSCMD_ARG_TGT_ARCH -and $env:VSCMD_ARG_TGT_ARCH -notin @('x64','amd64')) {
    throw 'x64 build requires x64-target Visual Studio Developer PowerShell.'
}
if (Test-Path -LiteralPath $Output) { throw "Output already exists. Choose a new directory: $Output" }
foreach ($tool in @('cargo', 'rustc', 'cl', 'link', 'cmake', 'ninja', $Python)) {
    if (!(Get-Command $tool -CommandType Application -ErrorAction SilentlyContinue)) {
        throw "Missing $tool. Install prerequisites yourself and run from the requested x86/x64 Visual Studio Developer PowerShell."
    }
}
if (!$env:VCINSTALLDIR -or !$env:WindowsSdkDir) {
    throw 'MSVC/Windows SDK environment unavailable. Open the requested architecture Developer PowerShell; no SDK is installed automatically.'
}
$hostInfo = & rustc -vV
if ($LASTEXITCODE -ne 0 -or !($hostInfo -match '^host: x86_64-pc-windows-msvc$')) { throw 'Installed Rust host must be x86_64-pc-windows-msvc.' }
$cefCacheFull = [IO.Path]::GetFullPath($CefCache)
$outputFull = [IO.Path]::GetFullPath($Output)
$repo = $PSScriptRoot
$target = Join-Path $repo $(if ($Architecture -eq 'x86') { 'target/cef-windows-x86' } else { 'target/cef-windows' })
$previousCef = $env:CEF_PATH
$previousTarget = $env:CARGO_TARGET_DIR
$extra = @()
if ($Archive) { $extra = @('--archive', (Resolve-Path -LiteralPath $Archive).Path) }
Push-Location -LiteralPath $repo
try {
    & $Python -B (Join-Path $repo 'tools/prepare_cef.py') --cache $cefCacheFull --arch $Architecture @extra
    if ($LASTEXITCODE -ne 0) { throw 'CEF preparation failed; no build attempted.' }
    $env:CEF_PATH = $cefCacheFull
    $env:CARGO_TARGET_DIR = $target
    & cargo build --locked --release --target $rustTarget --lib
    if ($LASTEXITCODE -ne 0) { throw 'Native build failed; no packaging attempted.' }
    $appDll = Join-Path $target "$rustTarget/release/chrome_rust.dll"
    & $Python -B (Join-Path $repo 'tools/package_cef.py') --cache $cefCacheFull --app-dll $appDll --output $outputFull --arch $Architecture @extra
    if ($LASTEXITCODE -ne 0) { throw 'Packaging failed; no release should be delivered.' }
    Write-Host "Built sandboxed CEF $Architecture bundle: $outputFull"
    Write-Host 'Keep the entire directory intact when running chrome-rust.exe.'
} finally {
    $env:CEF_PATH = $previousCef
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
}
