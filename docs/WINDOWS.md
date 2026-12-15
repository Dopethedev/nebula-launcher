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
3. ```powershell
   powershell -ExecutionPolicy Bypass -File scripts/build-windows.ps1
   ```
   or double-click `scripts/build-windows.bat`, or:
   ```powershell
   cargo build --release --locked --target x86_64-pc-windows-msvc
   ```
4. Result: `target\release\nebula-launcher.exe` (or `dist\Nebula-Launcher-*-windows-x86_64.zip`).
   Run `nebula-launcher.exe`, or `Nebula Launcher.bat`. No admin needed; data in `%APPDATA%`.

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

- Minecraft **Java 1.21.1** + Nebula downloads **Java 21** itself; no separate Java needed.
- WebView not used; native window. Offline usernames; serverless Friends (Iroh) need internet
  + **two internet connections** for a real cross-network test; Prism Launcher optional
  (`prismlauncher.exe`). Your real Minecraft saves are kept separate.
- **Not code-signed**; SmartScreen may warn "unknown publisher" → *More info → Run anyway*.
  No auto-update. Not tested on every Windows version/GPU here.
