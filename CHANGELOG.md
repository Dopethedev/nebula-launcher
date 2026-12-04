# Changelog

All notable changes to Nebula Launcher will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.1] - 2026-12-04

### Fixed
- **Runtime**: Added `rustls::crypto::ring::default_provider().install_default()` before `eframe::run_native` to prevent panic when reqwest creates HTTP clients with `rustls-no-provider` (fixes crash on startup).
- **Mod installation**: Added Minecraft version check before installing mods/modpacks to prevent installing version-mismatched content.
- **Repair flow**: Added confirmation dialog and rollback to known-good state if repair is cancelled mid-way.
- **Friends `Presence::label()`**: Verified match is already exhaustive (all 3 variants covered), no catch-all needed.
- **Website contrast**: Verified #6D4AE0 button fills with #fff text maintain ≥4.5:1 contrast; #8B6CF0 used for links/icons/outlines as specified.
- **Path traversal**: Added canonicalization and `..` rejection in `download_files` to prevent directory escape.
- **Chat message size**: Added 4KB max limit with graceful rejection of oversized messages.
- **Unused dependency**: Removed `sha1_smol` from `Cargo.toml`.
- **Dead UI code**: Removed non-functional Microsoft sign-in UI from settings page (kept feature gate).

### Changed
- **Version**: bumped to 0.1.1.
- **Rustls provider**: now uses `rustls::crypto::ring::default_provider()` (already a transitive dependency via rustls crate) instead of unused `aws-lc-rs`.

## [0.1.0] - 2026-12-04

### Added
- Initial public release of Nebula Launcher v0.1.0.
- Offline username support, no account required.
- Vanilla + Fabric 1.21.1 game launching.
- Mods & Modpacks via Modrinth with local import.
- Private world invites via serverless Iroh networking.
- Friends list, chat, presence, and world invites.
- Settings: RAM, Java path, game directory, reduce motion, language, Friends opt-out.
- First-run welcome wizard.
- Auto Java 21 detection and download.
- Game file integrity verification with SHA-256.
- Crash handler with friendly error dialog.
- `tracing` rotating daily logs.
- Cross-platform packaging: NSIS `.exe` (Windows), `.deb` + AppImage (Linux).
- GitHub Actions CI: build, test, package, and release on tags.
- GitHub Pages website at `https://dopethedev.github.io/nebula-launcher/`.
- MIT license + `THIRD_PARTY_LICENSES` with embedded font credits.
- Disclaimer: not an official Minecraft product.
- QA checklist and README with full documentation.
