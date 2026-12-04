# Changelog

All notable changes to Nebula Launcher will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.3] - 2026-12-04

### Fixed
- The first-run wizard shows installation controls for a fresh offline profile. Next becomes available when Minecraft 1.21.1 is ready.

## [0.1.2] - 2026-12-04

### Fixed
- **First-run wizard broken**: step 1 (username) could appear to have no forward path; restructured all 5 steps (username, RAM, game folder, install, ready) so **every step renders its content and its buttons** — **Back** (all but step 1), **Next** (enabled only when the step is valid, with a short hint when not), **Finish** on the last step. No first-run step can exist without a forward path. Fixed half-rendered/unreachable steps.

### Changed
- **RAM shown in GB, not MiB**, everywhere (first-run + Settings). Slider in **0.5 GB steps**, min **2 GB**, max ~**75%** system RAM, stored in **MB internally**, displayed e.g. **"4 GB"** / **"4 GB of 16 GB"**, hint **"Recommended: 4 GB"**. `format_ram_gb(4096) == "4 GB"`.

### Added
- `src/first_run.rs`: `Step::{ALL,COUNT,prev,next,is_first,is_last,index}`, pure `can_advance_step`, `render_ram_slider`, i18n `first_run.finish`, `first_run.ram` no longer says MiB, `first_run.ram_hint` says Recommended 4 GB.
- `src/offline.rs`: `RAM_MIN_MB`(2048), `RAM_STEP_MB`(512), `RAM_MAX_FRACTION`(0.75), `MB_PER_GB`, `RAM_RECOMMENDED_MB`(4096), `ram_max_mb`, `ram_max_gb`, `clamp_ram_mb`, `format_ram_gb`, `format_ram_amount`, `ram_recommended_hint`.
- **egui_kittest** dev-dependency + headless UI tests in `src/first_run.rs`: `no_first_run_step_without_forward_path`, `first_run_flow_clicking_next_reaches_final_screen` (find + click each button by label, type username, assert content + buttons, clicking Next reaches final + Finish completes), `ram_display_4096_mb_shows_4_gb`, `can_advance_username`.
- **Version** bumped to 0.1.2.

### Verified
- `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, full `cargo test --locked`, `cargo build`, `cargo build --locked --release` green. No `#[allow(dead_code)]`. No new features.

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
