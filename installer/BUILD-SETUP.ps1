param(
    [Parameter(Mandatory=$true)][string]$Work,
    [Parameter(Mandatory=$true)][string]$Output
)
$ErrorActionPreference = 'Stop'
if ($env:OS -ne 'Windows_NT') { throw 'Windows required.' }
$zipName = 'Chrome-Rust-CEF-0.1.0-beta.2-windows-x64.zip'
$releaseUrl = "https://github.com/ytkajjj-lang/CHROME-RUST/releases/download/v0.1.0-beta.2/$zipName"
$expected = '8e3faa2feb7412a287fb79c6d22c6f63a766036eab15f2372a7f4bacc0ee4fc7'
$workFull = [IO.Path]::GetFullPath($Work)
if (Test-Path -LiteralPath $workFull) { throw 'Use new build directory.' }
New-Item -ItemType Directory -Path $workFull | Out-Null
$zip = Join-Path $workFull $zipName
Invoke-WebRequest -Uri $releaseUrl -OutFile $zip -TimeoutSec 300
& (Join-Path $PSScriptRoot 'BUILD-FROM-VERIFIED-ZIP.ps1') -Zip $zip -ExpectedSha256 $expected -Version '0.1.0-beta.2' -Work (Join-Path $workFull 'compile') -Output $Output
