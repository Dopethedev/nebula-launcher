# Build Windows NSIS installer `.exe`. Version from Cargo.toml only.
$ErrorActionPreference = "Stop"
Set-Location (Resolve-Path (Join-Path $PSScriptRoot ".."))
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$out = "dist"
New-Item -ItemType Directory -Force -Path $out | Out-Null
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }
cargo packager -f nsis -r -o $out
if ($LASTEXITCODE -ne 0) { throw "cargo packager (nsis) failed with exit code $LASTEXITCODE." }
# cargo-packager NSIS default name -> required Nebula-Setup-<version>-x64.exe
$src = Get-ChildItem "$out\*.exe" | Where-Object { $_.Name -notmatch 'Nebula-Setup' } | Select-Object -First 1
if ($src) { Move-Item -Force $src.FullName (Join-Path $out "Nebula-Setup-$version-x64.exe") }
Get-ChildItem $out | Sort-Object Name
