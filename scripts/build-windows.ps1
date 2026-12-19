# Build Nebula Launcher for Windows (x86_64). Run on a Windows machine.
# Requires Rust (MSVC toolchain) + "Desktop development with C++" (Visual Studio Build Tools).
$ErrorActionPreference = "Stop"
Set-Location (Resolve-Path (Join-Path $PSScriptRoot ".."))

rustup target add x86_64-pc-windows-msvc
if ($LASTEXITCODE -ne 0) { throw "rustup target add failed with exit code $LASTEXITCODE." }
cargo fmt --check
if ($LASTEXITCODE -ne 0) { throw "cargo fmt --check failed with exit code $LASTEXITCODE." }
cargo clippy --locked --all-targets -- -D warnings
if ($LASTEXITCODE -ne 0) { throw "cargo clippy failed with exit code $LASTEXITCODE." }
cargo test --locked
if ($LASTEXITCODE -ne 0) { throw "cargo test failed with exit code $LASTEXITCODE." }
cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE." }

$ver = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$name = "Nebula-Launcher-$ver-windows-x86_64"
$out = Join-Path "dist" $name
New-Item -ItemType Directory -Force -Path $out | Out-Null

Copy-Item "target\release\nebula-launcher.exe" (Join-Path $out "nebula-launcher.exe") -Force
Copy-Item -Recurse "assets" (Join-Path $out "assets") -Force
Copy-Item "companion\dist\nebula-companion-0.1.0.jar" $out -Force
Copy-Item "website\README.txt" (Join-Path $out "README.txt") -ErrorAction SilentlyContinue

# portable launcher
Set-Content -Path (Join-Path $out "Nebula Launcher.bat") -Value '@echo off
start "" "%~dp0nebula-launcher.exe"'

Compress-Archive -Path $out -DestinationPath "dist\$name.zip" -Force
Write-Host "Built dist\$name.zip"
