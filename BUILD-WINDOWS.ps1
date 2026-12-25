param(
    [string]$CefCache = (Join-Path $PSScriptRoot '.cef-cache'),
    [string]$Archive,
    [string]$Output = (Join-Path $PSScriptRoot 'dist/Chrome-Rust-windows-x64'),
    [string]$Python = 'python'
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Build requires Windows x64 with installed MSVC and SDK.' }
if (Test-Path -LiteralPath $Output) { throw "Output already exists. Choose a new directory: $Output" }
foreach ($tool in @('cargo', 'rustc', 'cl', 'link', 'cmake', 'ninja', $Python)) {
    if (!(Get-Command $tool -CommandType Application -ErrorAction SilentlyContinue)) {
        throw "Missing $tool. Install prerequisites yourself and run from an x64 Visual Studio Developer PowerShell."
    }
}
if (!$env:VCINSTALLDIR -or !$env:WindowsSdkDir) {
    throw 'MSVC/Windows SDK environment unavailable. Open x64 Developer PowerShell; no SDK is installed automatically.'
}
$hostInfo = & rustc -vV
if ($LASTEXITCODE -ne 0 -or !($hostInfo -match '^host: x86_64-pc-windows-msvc$')) { throw 'Installed Rust host must be x86_64-pc-windows-msvc.' }
$cefCacheFull = [IO.Path]::GetFullPath($CefCache)
$outputFull = [IO.Path]::GetFullPath($Output)
$repo = $PSScriptRoot
$target = Join-Path $repo 'target/cef-windows'
$previousCef = $env:CEF_PATH
$previousTarget = $env:CARGO_TARGET_DIR
$extra = @()
if ($Archive) { $extra = @('--archive', (Resolve-Path -LiteralPath $Archive).Path) }
Push-Location -LiteralPath $repo
try {
    & $Python -B (Join-Path $repo 'tools/prepare_cef.py') --cache $cefCacheFull @extra
    if ($LASTEXITCODE -ne 0) { throw 'CEF preparation failed; no build attempted.' }
    $env:CEF_PATH = $cefCacheFull
    $env:CARGO_TARGET_DIR = $target
    & cargo build --locked --release --target x86_64-pc-windows-msvc --lib
    if ($LASTEXITCODE -ne 0) { throw 'Native build failed; no packaging attempted.' }
    $appDll = Join-Path $target 'x86_64-pc-windows-msvc/release/chrome_rust.dll'
    & $Python -B (Join-Path $repo 'tools/package_cef.py') --cache $cefCacheFull --app-dll $appDll --output $outputFull @extra
    if ($LASTEXITCODE -ne 0) { throw 'Packaging failed; no release should be delivered.' }
    Write-Host "Built sandboxed CEF bundle: $outputFull"
    Write-Host 'Keep the entire directory intact when running chrome-rust.exe.'
} finally {
    $env:CEF_PATH = $previousCef
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
}
