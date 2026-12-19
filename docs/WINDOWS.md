# Nebula Launcher on Windows

Nebula is native Rust + egui/eframe; the code is **Windows-compatible**
(`cfg!(target_os = "windows")` for `java.exe`, `prismlauncher.exe`, `%APPDATA%\.minecraft`,
Windows paths; `#[cfg(unix)]` for Unix-only `0600`/`PermissionsExt`, no `flatpak`;
no Linux-only shells). You build a Windows `.exe` **on Windows** (or via CI).

## Build on a Windows machine

1. Install **Rust** (MSVC): <https://rustup.rs> and **Visual Studio Build Tools**
   ("Desktop development with C++").
2. ```powershell
   rustup target add x86_64-pc-windows-msvc
   ```
3. To build the NSIS installer (`dist\Nebula-Setup-<version>-x64.exe`, requires `cargo-packager` and NSIS):
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/package.ps1
   ```
   Or build a portable `.zip` (`dist\Nebula-Launcher-*-windows-x86_64.zip`):
   ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/build-windows.ps1
   ```
   (or double-click `scripts/build-windows.bat`, or run `cargo build --release --locked --target x86_64-pc-windows-msvc`).
4. Run `Nebula-Setup-<version>-x64.exe` (installs per-user with Start Menu/Desktop shortcuts and uninstaller) or `target\release\nebula-launcher.exe` / `Nebula Launcher.bat`. No admin needed; data is stored in `%APPDATA%\nebulalauncher`.

Checks (same as Linux): `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo test --locked`, `cargo build --release --locked`.

## CI (no local Windows needed)

`.github/workflows/windows-build.yml` builds + packages on `windows-latest`
(`windows-x86_64` artifact). Run it, download the `.zip`, share with your friend.

## Cross-compiling from Linux (not officially verified here)

Not verified in this environment. Options: `x86_64-pc-windows-gnu` + **mingw-w64**,
or `x86_64-pc-windows-msvc` + `cargo-xwin`; then `cargo build --release --locked --target …`.
Prefer building on Windows / CI.

## Playing on Windows

- Defaults to Minecraft **Java 1.21.1** (and supports other versions/loaders via `.mrpack` modpacks). Nebula downloads **Java 21** automatically; no separate Java needed.
- WebView not used; native window. Offline usernames and custom skins work locally; serverless Friends (Iroh) need internet
  + **two internet connections** for a real cross-network test; Prism Launcher optional
  (`prismlauncher.exe`). Your real Minecraft saves are kept separate.
- **Code signing:** See **Code signing** below. When no certificate is configured, Windows SmartScreen may warn "unknown publisher" → *More info → Run anyway*.
- **Updates:** Checks GitHub Releases in-app and verifies `SHA256SUMS.txt` plus Ed25519 signature (`SHA256SUMS.txt.sig`) before offering a one-click **Launch update** button (never updates silently). Not tested on every Windows version/GPU here.

## Code signing (removing SmartScreen warnings)

Removing Windows SmartScreen warnings requires a **CA-issued Authenticode certificate** (a self-signed certificate will still trigger SmartScreen). Common options:

- **Open-source (free):** [SignPath Foundation](https://signpath.org/) (recommended for MIT-licensed OSS projects)
- **Cloud signing:** Microsoft **Azure Trusted Signing**
- **Standard `.pfx` cert:** OV/EV code-signing certificate from a trusted CA (e.g., Certum, DigiCert, Sectigo)

The [release workflow](../.github/workflows/release.yml) automatically signs **both** `nebula-launcher.exe` (before NSIS packaging) and `Nebula-Setup-<version>-x64.exe` (after packaging), retries timestamp servers (DigiCert → Sectigo), runs `signtool verify /pa /v`, and deletes the temporary `.pfx` in a `finally` block.

To enable it with a `.pfx` certificate:

1. Base64-encode the certificate locally (do **not** commit the `.pfx` or paste it in chat):
   ```powershell
   [Convert]::ToBase64String([IO.File]::ReadAllBytes("path\to\codesign.pfx")) | Set-Clipboard
   ```
2. In GitHub → **Settings → Secrets and variables → Actions**, add:
   - `WINDOWS_CERT_PFX` — the base64 string from step 1
   - `WINDOWS_CERT_PASSWORD` — the `.pfx` password
3. Push the next `vX.Y.Z` release tag; CI signs and verifies both Windows binaries before generating `SHA256SUMS.txt`.
