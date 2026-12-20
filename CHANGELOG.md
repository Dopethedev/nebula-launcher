# Changelog

All notable changes to Nebula Launcher will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.22] - 2026-12-20

### Added
- **Pixel-Art UI Redesign & 8 Handcrafted Themes** (`src/theme.rs`, `src/background.rs`, `src/dashboard.rs`, `src/library.rs`, `src/mods_page.rs`, `src/main.rs`, `assets/pixel-*.jpg`): embedded crisp nearest-neighbor pixel-art hero banners (`Nebula`, `Smash`, `Moss`) and cabin instance thumbnail, crisp 9×9 pixel-art bitmap icons and ringed-planet logo, **8 live-previewed themes** (`Obsidian` with `Midnight` config alias, `Smash`, `Ender`, `Nether`, `Moss`, `Twilight`, `OLED Black`, `Paper`), `Pixel Sharp` / `Modern Soft` corner style toggle, animated sliding `toggle_switch`, smooth exponential hover/nav/page transitions, and a top-bar quick theme swatch switcher.

### Fixed
- **WCAG Contrast & Light (`Paper`) Theme Polish** (`src/theme.rs`, `src/background.rs`, `src/dashboard.rs`, `src/console.rs`, `src/world_page.rs`, `src/friends_page.rs`, `src/main.rs`): switched button/badge contrast to WCAG relative luminance with `on_accent_color()`, gave `Paper` a terracotta accent (`#C2410C`), clipped rounded hero scrim via a cached gradient texture (wider fade on `Paper`), showed the header search bar on `Invites`, styled `Console` `Info`/`Warn`/`Error`/`Debug` filters semantically, replaced legacy checkboxes on `Worlds`/`Console` with `toggle_switch`, fixed the invisible `Disconnect` button on `Worlds` in light mode, made `Saved server addresses` full-width when Friends is off, fixed `theme_card` overflow/inner notches, and improved `toggle_switch` hit-area/focus/disabled/a11y.
- **Dedicated Server Loopback & Version Tracking** (`src/server.rs`): enforces `server-ip=127.0.0.1` so `online-mode=false` dedicated servers never bind to `0.0.0.0` outside Iroh's tunnel, and tracks `fabric-server.meta` so changing `mc_version` fetches the right server JAR.
- **JVM, Loader, Modpack & Instance Safety** (`src/offline.rs`, `src/setup/loaders.rs`, `src/content/modrinth.rs`, `src/content/pack.rs`, `src/instances.rs`): prevents `JvmPreset::Auto` and `-XX:+ZGenerational` from crashing Java 8/11/17/unknown, fixes NeoForge `1.20.1` prefix (`47.1.`), verifies Forge/NeoForge installer SHA-1 sidecars via `sha1_smol`, rejects invalid explicit `pack_release` IDs instead of silently falling back, fixes Windows case-insensitive companion/rename checks, writes `.nebula-pack.json` inside the rollback-protected swap block, and adds two-step delete confirmation for instances.

### Changed
- **Packaging, Website & Download Links** (`Cargo.toml`, `website/index.html`, `docs/QA_CHECKLIST.md`): removed stale `assets/hero-solar-flare.jpg` resource, updated website theme copy, and updated all download links, checksum link, release notes link, and copy snippets to `v0.1.22`.

## [0.1.21] - 2026-12-20

### Fixed
- **Modpack Update Rollback Safety** (`src/content/pack.rs`): restores moved `saves/`, `nebula-backups/`, `screenshots/`, `logs/`, resource/shader packs on failed modpack update rollback (and keeps staging files on rollback failure) instead of deleting them; enforces case-insensitive `.nebula` override guards, caps override extraction at 2 GiB, preserves user `options.txt`/`servers.dat`, and sanitizes exported `.mrpack` filenames.
- **Windows Hardlink Cache Compatibility** (`src/content/cache.rs`): marks cached mod blobs read-only only on Unix so deleting, updating, or overriding hardlinked JARs no longer fails with `PermissionDenied` on Windows; fixes `saved_bytes` calculation (`links - 2`).
- **Installer & Console Security** (`src/setup/loaders.rs`, `src/setup/mod.rs`, `src/console.rs`): blocks path traversal in Forge/NeoForge `install_profile.data` and version IDs, fixes infinite loops on cyclic `{KEY}` processor args, rejects oversized ZIP entries instead of truncating, redacts all token occurrences per line plus `Bearer`/`access_token`/`accessToken`/`refresh_token`, and tail-reads `latest.log`.
- **Iroh P2P Friends & World Tunnel Hardening** (`src/friends/*`, `src/worlds/*`): uses `NamedTempFile` for private keys/friends/chats, backs up corrupt `friends.json`, strips control/bidi characters from peer names, fixes `SkinReceived` trimmed usernames, adds per-peer connection cap + idle timeout + mod transfer semaphore + write timeouts, splits friend vs stranger rate limits, rejects zero-byte chunk loops, enforces `ChatAck` + history cap + safe timestamps, prevents cross-token `JOIN_WORLD` hijacking, closes the `kick()` registration race, sends clean QUIC close on guest drop, rejects trailing postcard bytes, and matches invite usernames case-insensitively.
- **Launcher, Server, Mod Locks & UI Fixes** (`src/offline.rs`, `src/server.rs`, `src/content/modrinth.rs`, `src/content/setup_share.rs`, `src/mods_page.rs`, `src/main.rs`, `src/instances.rs`, `src/world_backup.rs`, `src/update.rs`, `src/auth.rs`, `src/dashboard.rs`, `src/background.rs`, `src/splash.rs`, `src/friends_page.rs`, `src/world_page.rs`): enables `JvmPreset::Auto` at launch, hardens `parse_java_major` and Java 24/25 ZGC fallback, tracks background server stop handles (15s graceful shutdown) and preserves `white-list=true`, hardens `.nebula-mod-locks.json` and P2P custom JAR staging, retains disabled `.jar.disabled` mods in index, fixes dead DataPacks Details button, details repaint stall, picker/update-check instance-switch races, deferred `low_end_mode` toggle, `BumpRam4Gb` clamping for instances/packs, Windows `java.exe` detection, instance ID limits, `duplicate()` playtime reset, bounded screenshot decoding, millisecond auto-backup sorting, Linux arch matching in updater, OAuth `expires_in`, modpack banner metadata, typing throttle + chat char limit, collapsed-rect NaN UVs, splash skip on low uptime, and clearing stale host/join names on failure.
- **CI, Packaging Scripts & Website** (`.github/workflows/*`, `scripts/*`, `website/index.html`, `website/styles.css`): adds tag/version match guard, PowerShell `$LASTEXITCODE` checks, `signtool` empty-password/`[version]` sort/`https://` TSA fixes, CRLF-stripped `SHA256SUMS.txt`, pinned `cargo-packager 0.11.8`, Ed25519 `validate=True` + 32-byte pubkey check, `microsoft_login` feature check in CI, `pages.yml` concurrency guard, `rustfmt, clippy` in `windows-build.yml`, AppImage cleanup/error handling, mobile CSS wrapping/`scroll-margin-top`/`forced-colors`, guarded JS DOM refs, and debounced copy feedback.

### Changed
- **Website Download Links & QA Checklist** (`website/index.html`, `docs/QA_CHECKLIST.md`): updated download links, checksum link, release notes link, and copy snippets to `v0.1.21`.

## [0.1.20] - 2026-12-20

### Fixed
- **Missing Fabric API in Server Optimization & Low-End Bundles** (`src/content/modrinth.rs`): added **Fabric API (`P7dR8mSH`)** to both `SERVER_OPT_MODS` and `LOW_END_MODS`. Live Fabric `1.21.1` server boot testing caught that `ServerCore` requires `fabric-api-base`, `fabric-command-api-v2`, and `fabric-lifecycle-events-v1` even though Modrinth's API reports zero required dependencies for it (and `Entity Culling` / `Sodium` depend on Fabric API modules on Fabric). Re-verified with a full headless Fabric `1.21.1` server boot (`56 mods loaded`, `Done (4.172s)`, TCP accepted, graceful exit `0`, `0` errors).

### Changed
- **Website Download Links & QA Checklist** (`website/index.html`, `docs/QA_CHECKLIST.md`): updated download links, checksum link, release notes link, and copy snippets to `v0.1.20`.

## [0.1.19] - 2026-12-19

### Fixed
- **Java 24/25 ZGC Startup Compatibility** (`src/offline.rs`): stopped passing the removed `-XX:+ZGenerational` flag on Java 23+ (JEP 490), preventing warnings and startup failures on modern JVMs.
- **Mod Lock Migration & Enforcement** (`src/content/modrinth.rs`): toggling a mod between `.jar` and `.jar.disabled` now migrates its lock entry in `.nebula-mod-locks.json`, `remove_installed_file()` refuses to delete locked mods, and `apply_mod_updates()` validates `portable_name` and skips locked mods.
- **Non-Blocking Dedicated Server Stop & Scan Safety** (`src/server.rs`): **Stop Server** now stops gracefully on a background thread (`stop_in_background()`) instead of blocking the UI thread; `scan_client_only_mods()` skips symlinks and caps scanning at 250 JARs.
- **Crash Insights Timeout, Screenshot Opener & Reset Cleanup** (`src/console.rs`, `src/instances.rs`, `src/main.rs`): capped optional `mclo.gs` insights fetch to 6s so the uploaded link displays immediately; replaced `open_folder()` on screenshot files with `open_screenshot_file()`; cleared `session_started` and `confirm_close_host` on launcher reset.
- **Website Accessibility, Copy Fallback & CSS Polish** (`website/index.html`, `website/styles.css`): added hidden `<textarea>` fallback + error feedback on **Copy** buttons, WAI-ARIA tablist semantics + `ArrowLeft`/`ArrowRight`/`Home`/`End` keyboard nav + screenshot preloading on showcase tabs, `isolation: isolate` on `.hero`, and `object-fit: contain` on `.window-viewport img`.
- **Deterministic CI** (`src/setup/mod.rs`): marked live-network test `imported_save_opens_and_repair_restores_damaged_file` as `#[ignore]` to eliminate transient Mojang CDN timeouts in CI.

### Changed
- **Website Download Links & QA Checklist** (`website/index.html`, `docs/QA_CHECKLIST.md`): updated all download links, checksum link, release notes link, and copy snippets to `v0.1.19`.

## [0.1.18] - 2026-12-19

### Added
- **Optimize Server Mod Stack & `server.properties` Tuning** (`src/content/modrinth.rs`, `src/server.rs`): added a 1-click **Optimize Server** button in Dedicated Server Mode that installs 7 verified server-safe Fabric mods (**Lithium**, **FerriteCore**, **ModernFix**, **ScalableLux**, **Krypton**, **ServerCore**, **Very Many Players** — zero client-only mods), tunes `view-distance`/`simulation-distance`/`network-compression-threshold`/`sync-chunk-writes`, matches `-Xms == -Xmx`, and scans `mods/*.jar` for accidentally added client-only mods (`fabric.mod.json` `environment: "client"`).
- **Expanded Low-End Preset & Smart JVM GC Presets** (`src/content/modrinth.rs`, `src/offline.rs`, `src/instances.rs`, `src/main.rs`): expanded `LOW_END_MODS` from 5 → **9** verified Fabric `1.21.1` mods (added **ModernFix**, **ScalableLux**, **Krypton**, **BadOptimizations**); added `JvmPreset` (`Auto`, `LowEndG1`, `StandardG1`, `HighEndZgc`) with matched `-Xms == -Xmx` and automatic `-XX:+UseCompactObjectHeaders` when Java 25+ is detected.
- **Mod Version Locks & Automatic Pre-Update World Backups** (`src/content/modrinth.rs`, `src/mods_page.rs`, `src/world_backup.rs`): added per-instance `.nebula-mod-locks.json` pinning with **Lock/Unlock** controls and `LOCKED` badges, plus rolling `auto-` world zip backups (retaining the last 5 per world without touching manual backups) triggered automatically before bulk mod or modpack updates.
- **Bulk Mod Update Picker & Inline Changelogs** (`src/content/modrinth.rs`, `src/mods_page.rs`): replaced blind **Update all** with per-mod selection checkboxes (**Update selected**) and expandable Modrinth changelog notes inline.
- **One-Click Crash Fixes & `mclo.gs` Insights API** (`src/console.rs`, `src/main.rs`): added actionable crash-diagnosis buttons (**Bump RAM to 4 GB**, **Open Settings (Java)**, **Open Mods**, **Enable Low-End Mode**) and defensive parsing of `GET https://api.mclo.gs/1/insights/{id}` after uploading a redacted log.
- **Iroh Per-Guest Route/RTT Pills, NAT Diagnostics & Host Close Guard** (`src/worlds/mod.rs`, `src/world_page.rs`, `src/main.rs`): added color-coded `Direct`/`Relayed` + RTT pills, host endpoint/relay/avg-RTT diagnostics, and a **Keep hosting?** close guard offering **Minimize & keep hosting**, **Stop & exit**, or **Cancel** when sharing a world or running a dedicated server.
- **Playtime Tracking, Screenshots Gallery, Options Sync & `modrinth://` Deep Links** (`src/instances.rs`, `src/content/modrinth.rs`, `src/mods_page.rs`, `src/main.rs`): wired live session playtime recording, added a lazy-thumbnail **Screenshots Gallery** and 1-click **Sync options.txt & resource packs to all instances** under **Settings**, and added safe `modrinth://<kind>/<slug>` CLI deep-link routing into **Mods**.

### Changed
- **Website Download Links & QA Checklist** (`website/index.html`, `docs/QA_CHECKLIST.md`): updated download links, checksum link, release notes link, and copy snippets to `v0.1.18`.

## [0.1.17] - 2026-12-19

### Added
- **Headless Fabric Dedicated Server Mode** (`src/server.rs`, `src/main.rs`): added a collapsible **Dedicated Server Mode (10–20+ players)** card on **Worlds** that downloads the official Fabric server launcher JAR from `meta.fabricmc.net` (HTTPS-only, 64 MiB cap, PK header check), requires explicit Mojang EULA acceptance, writes tuned `server.properties` (`online-mode=false`, preserving custom keys), launches headless (`nogui`) with optional low-end G1GC flags, streams live logs, stops gracefully, and connects directly to Nebula's existing **Iroh** tunnel via **Share via Iroh**.
- **Local Modrinth Disk Cache** (`src/content/modrinth.rs`): added SHA-256-keyed atomic JSON caching under `<cache_dir>/modrinth-cache/` (10 min TTL for searches, 1 hour TTL for project details) with stale-cache fallback on network/API errors.
- **Animated Progress Bar with Speed & ETA** (`src/dashboard.rs`): upgraded the status-bar progress indicator to a smooth animated gradient bar with leading-edge glow (respecting `reduce_motion`) plus live throughput (`X.X/s`) and ETA (`~12s left`).
- **Host Capacity Warnings & Telemetry** (`src/world_page.rs`): added live `X/16 slots` and `HIGH LOAD` badges plus threshold warnings at 5+ players, 8+ players, 16/16 full tunnel, and low free RAM (<1536 MB, cached every 2.5s).

### Changed
- **Website Download Links & Release Hardening** (`website/index.html`, `.github/workflows/release.yml`, `docs/WINDOWS.md`, `docs/screenshots/`, `website/assets/screenshots/`): updated download links and copy snippets to `v0.1.17`, refreshed full-bleed `1150×740` screenshots, and hardened Authenticode signing to sign and verify both `nebula-launcher.exe` and the NSIS installer.

## [0.1.16] - 2026-12-19

### Added
- **One-Click Low-End / Performance Preset** (`src/content/modrinth.rs`, `src/content/mod.rs`, `src/offline.rs`, `src/instances.rs`, `src/mods_page.rs`, `src/main.rs`): added a **Low-End preset** button in **Mods & Modpacks → Mods** that installs Sodium (`AANobbMI`), Lithium (`gvQqBUqZ`), FerriteCore (`uXXizFIs`), Entity Culling (`NNAgCjsB`), and ImmediatelyFast (`5ZwdcRci`) via the SHA-512 cache (skipping unavailable mods and preserving existing different versions), tunes `options.txt` atomically while keeping unrelated keys/keybinds, and enables tuned low-overhead G1GC flags (`low_end_mode`, also toggleable under **Settings → Offline**, skipped when custom GC flags are supplied).
- **New Nebula & Space Logo** (`assets/app-icon.svg`, `assets/app-icon.png`, `assets/app-icon.ico`, `assets/icons/`, `website/assets/app-icon.svg`, `src/theme.rs`): replaced the flat circle icon with a layered space/nebula vector emblem featuring blue/violet/magenta clouds, starfield, seamless tilted accretion ring, shadowed planet core, central pulsar star, and glass bevel rim, plus matching in-app `theme::mark` / `mark_with_palette`.

### Changed
- **UI Polish, Smooth Animations & Repaint Optimizations** (`src/theme.rs`, `src/background.rs`, `src/splash.rs`, `src/dashboard.rs`, `src/main.rs`): cached `apply_visuals()` when theme/accent/`reduce_motion` are unchanged; stopped permanent 500 ms idle toast wakeups when no toasts are visible; reduced splash polling from 8 ms to 16 ms (~60 FPS); added frosted-glass top specular hairlines and hover tonal elevation on cards; added smooth 0.18s cubic ease-out page fade/settle transitions and lerped nav icon/label/pill states; smoothed Play banner star twinkle and status-bar dot pulse to 33 ms (~30 FPS) with subtle drifting nebula glow wisps; removed unused `BACKGROUND` constant.
- **Website Download Links** (`website/index.html`): updated download links, checksum link, release notes link, and copy snippets to `v0.1.16`.
- **Repository & Documentation Cleanup**: removed tracked `dist/` binaries, scratch screenshots, unused `website/images/` duplicates, and leftover `v0.1.0` `website/downloads/` binaries; split `NOTICE` out from `LICENSE`; moved scripts to `scripts/` and guides to `docs/`; rewrote `README.md`; replaced identical stale `docs/screenshots/*.png` captures; updated `BUILDING.md`/`WINDOWS.md`/`QA_CHECKLIST.md`/`AUDIT.md`/`RELEASE_PROGRESS.md`; and refreshed `THIRD_PARTY_LICENSES`.

## [0.1.15] - 2026-12-11

### Added
- **Cosmic Opening Animation & Async Startup** (`src/splash.rs`, `src/main.rs`, `src/launcher.rs`, `src/i18n.rs`): added a 2.25s animated opening splash screen (inward convergence streaks, ignition shockwaves, drifting nebula clouds, parallax starfield, dual counter-tilted accretion rings with orbiting motes, kinetic staggered `"Nebula"` wordmark with specular sheen, gradient progress capsule with live startup status, and smooth portal dissolve), moved initial `FriendsService::start` off the UI thread so the window opens immediately, added click/`Space`/`Enter`/`Esc` skip + `reduce_motion` auto-skip, and added **Show opening animation on startup** + **Replay intro** under **Settings → Appearance**.

## [0.1.14] - 2026-12-09

### Security
- **Overlay IPC Per-Session Authentication** (`src/overlay.rs`, `src/skin_server.rs`, `src/launcher.rs`, `src/main.rs`, `companion/`): generated a fresh 256-bit `NEBULA_OVERLAY_TOKEN` per Minecraft launch passed strictly via child environment variables, updated `NebulaOverlayBridge` (rebuilt `nebula-companion-0.1.0.jar`) to authenticate `.nebula-overlay/inbox/*.json` actions and reject symlinked overlay paths, and enforced constant-time token verification (`constant_time_eq`) when polling inbox actions.
- **Workflow Permissions & Windows Authenticode Hook** (`.github/workflows/windows-build.yml`, `.github/workflows/release.yml`): added explicit read-only `permissions` on `windows-build.yml` and added an optional Authenticode `signtool` hook (`WINDOWS_CERT_PFX` / `WINDOWS_CERT_PASSWORD`) before Windows checksum and provenance generation.

### Changed
- **Website Download Links & Pages Sync** (`website/index.html`, `.github/workflows/pages.yml`): updated download links and copy snippets to `v0.1.14` and configured git bot identity for automatic `gh-pages` deployments.

## [0.1.13] - 2026-12-09

### Security
- **Signed Auto-Updates Enabled** (`src/update.rs`, `.github/workflows/release.yml`): activated the official Ed25519 update signing key (`NEBULA_UPDATE_SIGNING_KEY` / `NEBULA_UPDATE_PUBKEY`), embedded the official public key fallback (`DEFAULT_OFFICIAL_UPDATE_PUBKEY`) for `Dopethedev/nebula-launcher`, and switched CI release signing to zero-dependency OpenSSL with pre-publish signature verification for `SHA256SUMS.txt.sig`.
- **RustSec Advisory Patch** (`Cargo.lock`): updated `serde_json` (`1.0.154` → `1.0.157`) to resolve `RUSTSEC-2026-0649`, `RUSTSEC-2026-0650`, and `RUSTSEC-2026-0659`, and updated yanked `serde` (`1.0.229` → `1.0.230`).
- **Supply-Chain & Reproducible JAR Gates** (`deny.toml`, `.github/workflows/ci.yml`, `.github/workflows/release.yml`, `skin-agent/build.sh`, `companion/build.gradle`): added `cargo-deny` advisory/license/ban/source enforcement and byte-for-byte source rebuild verification for `nebula-skin-agent.jar` and `nebula-companion-0.1.0.jar`.

### Changed
- **Website & Auto-Deploy** (`website/index.html`, `.github/workflows/pages.yml`): updated download links and copy snippets to `v0.1.13` and added automated `gh-pages` deployment from `website/`.

## [0.1.12] - 2026-12-09

### Security
- **Self-Updater & Release Hardening** (`src/update.rs`, `src/main.rs`, `.github/workflows/release.yml`, `Cargo.toml`): enforced HTTPS GitHub-only update URLs/redirects, anti-downgrade version checks, streaming SHA-256 verification with size limits, optional Ed25519 signature verification (`SHA256SUMS.txt.sig` via `NEBULA_UPDATE_PUBKEY`), Sigstore build provenance attestations, scoped CI job permissions, release profile hardening (`lto`, `strip`, `panic = "abort"`), Linux RELRO/PIE linker flags, and safe `webbrowser_open` URL validation.
- **P2P Custom Mod Trust Gate** (`src/content/setup_share.rs`, `src/main.rs`, `src/friends/protocol.rs`): kept Modrinth mods auto-syncing while prompting for explicit user confirmation before downloading unverified custom local `.jar` mods over Iroh, and validated mod JAR archives before persisting into `mods/`.
- **Loopback `SkinServer` & Overlay IPC Hardening** (`src/skin_server.rs`, `src/overlay.rs`): enforced strict `Host` header validation and `Origin`/`Referer` rejection to stop DNS rebinding and browser CSRF, added an ephemeral per-server token on `/nebula-skin/` URLs, added connection caps/timeouts, and added symlink and action validation for `.nebula-overlay`.
- **Iroh P2P Rate Limits & Bounds** (`src/friends/protocol.rs`, `src/friends/model.rs`, `src/worlds/mod.rs`): added connection/stream concurrency caps, per-peer rate limiting, chat/invite size and history limits, `0600` key/chat file permissions, self-join blocking, and faster slot release on rejected world probes.
- **Archive, Cache & Skin Safeguards** (`src/content/pack.rs`, `src/content/cache.rs`, `src/skin.rs`, `src/setup/mod.rs`): added `.mrpack` zip-bomb compression-ratio checks, read-only hardlink cache blobs, `64×64` / `8 MiB` skin PNG decode limits, and companion mod symlink guards.

### Changed
- **Website Download Links** (`website/index.html`): updated download links and copy snippets to `v0.1.12`.

## [0.1.11] - 2026-12-09

### Added
- **Auto-Sync Host Setup & Mods on Friend Join** (`src/main.rs`, `src/invites_page.rs`, `src/instances.rs`, `src/content/setup_share.rs`, `src/friends/protocol.rs`): clicking **Sync & Join** (or **Join World**) on a friend's invite automatically installs/switches to a matching `.mrpack` modpack or creates and installs a matching Minecraft version + loader instance, downloads missing Modrinth mods, and securely streams non-Modrinth custom `.jar` mods directly P2P over Iroh from the host before connecting.
- **Data Packs Manager & 1-Click `.mrpack` Updater** (`src/content/modrinth.rs`, `src/content/pack.rs`, `src/mods_page.rs`): browse, import, enable/disable, and remove world data packs (`saves/<world>/datapacks`) per world, plus check and apply catalog `.mrpack` modpack updates atomically while preserving saves, backups, screenshots, logs, and user settings.
- **Shared Mod Cache with Hardlinks** (`src/content/cache.rs`, `src/content/mod.rs`, `src/mods_page.rs`): content-addressable SHA-512 blob cache (`mod-cache`) that hardlinks shared mods and assets across setups and modpacks without duplicate downloads, with live space-saved stats and **Clear cache**.
- **In-Game Social Overlay** (`companion/`, `src/overlay.rs`, `src/setup/mod.rs`, `src/main.rs`): updated `nebula-companion-0.1.0.jar` for Fabric/Quilt `1.21.1` with **`F8`**, Pause & Title Screen **Nebula Social** panel (share local world, friend list, 1-click invites, live chat, invite inbox) and non-intrusive top-right HUD notifications, auto-synced before launch.
- **World Save Backups & Restore** (`src/world_backup.rs`, `src/dashboard.rs`, `src/main.rs`): zip backups of `saves/<world>` with list, atomic swap restore, delete, and zip-slip/symlink protections.
- **One-Click `mclo.gs` Log Upload** (`src/console.rs`): sensitive token redaction, 25,000-line / 9 MiB tail truncation, automatic clipboard copy, and inline link banner.
- **Custom / Linux Wrapper Commands** (`src/offline.rs`, `src/instances.rs`, `src/main.rs`): wrap Minecraft Java launches per instance or globally with commands like `gamemoderun` or `mangohud`.

### Changed
- **Website Download Links** (`website/index.html`): updated download links and copy snippets to `v0.1.11`.

## [0.1.10] - 2026-12-09

### Changed
- **Redesigned Friends UI** (`src/friends_page.rs`, `src/dashboard.rs`, `src/world_page.rs`): two-column layout with clear Friend Card (`Copy Friend Code`, inline rename, copy ID), unified single-field Add a Friend with optional Minecraft username override, clearer Friend Requests and Friend rows (inline MC edit, Chat, Invite, 2-step Remove), right-side live Chat & 3-step onboarding guide, contextual world status strip, page header subtitles, and cleaner bottom-left profile card spacing.
- **Cross-Network P2P Multiplayer Optimizations** (`src/worlds/mod.rs`, `src/friends/protocol.rs`, `src/main.rs`): tuned QUIC transport (3ms max ACK delay, 80ms initial RTT, 4 MiB stream receive / 16 MiB send windows, 4s keepalives), 2s `endpoint.online()` warmup + 15s connect timeout, 64 KiB buffered TCP/QUIC bridge copies, early `TCP_NODELAY`, concurrent P2P stream cap of 16, debounced LAN world health checks, concurrent friend presence checks, and Tokio worker pool scaling (`4..=8`).

### Fixed
- **Friends, Invites & World Session Safety** (`src/friends/model.rs`, `src/friends/protocol.rs`, `src/world_page.rs`, `src/invites_page.rs`, `src/skin_server.rs`, `src/main.rs`): enforced peer authorization on chat/invites/accept/presence/skin messages, serialized atomic persistence for friends & chat histories, checked modpack MC version/loader on invites, fixed Invite Switch & Launch mode ordering, cleared stale session state and superseded join/host tasks, normalized skin server UUID lookups & stale self-skin cleanup, and fixed `query_param` edge cases.
- **Launcher, Console, Content & Updates** (`src/console.rs`, `src/instances.rs`, `src/offline.rs`, `src/setup/loaders.rs`, `src/content/`, `src/mods_page.rs`, `src/update.rs`, `src/first_run.rs`, `src/setup_page.rs`, `src/setup/mod.rs`): lossy UTF-8 console log reading (prevents pipe deadlocks), Java PATH detection & persistent resolution inputs in Instances, IPv6 legacy server address parsing & Quick Play version guard, atomic backup/rollback on mod updates, Quilt/Forge/NeoForge local `.jar` mod imports, strict `SHA256SUMS.txt` matching & HTTP update timeouts, and First-Run custom game dir persistence.
- **Website Download Links** (`website/index.html`): updated download links and copy snippets to `v0.1.10`.

## [0.1.9] - 2026-12-08

### Added
- **Host Controls & World Co-op Polish** (`src/worlds/mod.rs`, `src/world_page.rs`, `src/main.rs`): live connected guest list (route/RTT and duration), **Kick** (disconnect + revoke), **Lock/Unlock world** to pause new joins, 1-click Nebula Friends and custom username invites from Worlds, and `SkinServer` session authorization for custom-invited players.
- **One-Click "Install & Join" for Modpack Invites** (`src/content/pack.rs`, `src/content/modrinth.rs`, `src/friends/protocol.rs`, `src/invites_page.rs`): tracks Modrinth project/version IDs on installed packs and `InviteSetupInfo`, offering an **Install & Join** button on missing-pack invites that downloads, activates, and auto-joins the friend's world.
- **`.mrpack` Modpack Export & Instance Controls** (`src/content/pack.rs`, `src/instances.rs`, `src/mods_page.rs`): export any custom instance or installed modpack as a `.mrpack` archive (resolving Modrinth CDN downloads + hashes and bundling `overrides/` without saves/logs/companion), plus `720p`/`1080p`/`1440p` resolution presets and badge color swatches in Instance Settings.
- **In-App Verified Update Launch** (`src/update.rs`, `src/main.rs`): adds a **Launch update** button in the update banner once a download passes SHA-256 verification.

### Fixed
- **Profile Switcher Chevron** (`src/dashboard.rs`): replaced missing-glyph `\u{25BE}` (`▾`) with a painted vector chevron on the header profile pill and sidebar profile card.

### Changed
- **Website Refresh** (`website/index.html`): updated hero, feature highlights, quick-start steps, and preview captions to reflect all-loader instances, custom skins, host controls, `.mrpack` export, and invite pack sync.

## [0.1.8] - 2026-12-07

### Added
- **Quick Offline Profile & Skin Switcher** (`src/launcher.rs`, `src/dashboard.rs`, `src/main.rs`): save multiple offline player profiles (username, skin PNG path, and Classic/Slim arm model) and swap profiles in 1 click from the top header pill, bottom-left sidebar profile card, or Settings, with automatic local skin server updates and friend skin re-broadcast.

## [0.1.7] - 2026-12-07

### Added
- **In-game custom offline skins & P2P friend skin sync** (`skin-agent/`, `src/skin_server.rs`): local loopback Yggdrasil skin & session server (`SkinServer`) plus `nebula-skin-agent.jar` renders your 64×64 / 64×32 PNG skin (with Classic or Slim Alex arm model) inside Minecraft and syncs custom skins with friends over `FriendMsg::ProfileSkin`.
- **All-version / all-loader `.mrpack` modpacks** (`src/content/pack.rs`, `src/content/modrinth.rs`): browse and install `.mrpack` modpacks across any Minecraft version and loader (Vanilla, Fabric, Quilt, Forge, NeoForge), with an **All Minecraft versions** toggle on the Modpacks tab.
- **Mod Enable/Disable, Remove & Update Check** (`src/mods_page.rs`, `src/content/modrinth.rs`): toggle installed mods, resource packs, and shaders via `.disabled`, remove files cleanly, and check/apply updates from Modrinth hashes.
- **Game-log LAN detection & Auto-host** (`src/console.rs`, `src/world_page.rs`, `src/main.rs`): detects `"Local game hosted on port ..."` from game logs on Vanilla, Forge, NeoForge, Quilt, and non-`1.21.1` versions, with an **Auto-host when Open to LAN is detected** setting (and local offline `/session/minecraft/hasJoined` session authorization for allowed friends).
- **Smart World Invites & universal setup sync** (`src/friends/protocol.rs`, `src/invites_page.rs`, `src/content/setup_share.rs`): `WorldInviteMeta` attaches host Minecraft version, loader, pack name, mod count, and inline setup manifest; invite cards warn on mismatch and offer **Switch setup** or **Sync mods** across Fabric, Quilt, Forge, and NeoForge.
- **Quilt `1.21.1` companion support**: installs `nebula-companion-0.1.0.jar` alongside Fabric `1.21.1`.

## [0.1.6] - 2026-12-07

### Added
- Dedicated **Invites** tab (`src/invites_page.rs`) and sidebar live-invite badge for live world invitations only, where players can click an invite or **Join World** to join immediately.
- Compact **Invite box** card on the Play rail when live invites are present, plus clickable 12-second invite toast notifications (**Join** / **Open Invites**) and OS window attention alerts.

### Changed
- Incoming friend world invites go into the Invite Box instead of auto-joining immediately.
- Unified world invite sending with clear disabled tooltips when not hosting and async delivery feedback.
- Added `FriendMsg::WorldInviteRevoked` and presence-based pruning so revoked, closed, or offline host invites clear automatically from the Invite Box.

## [0.1.5] - 2026-12-07

### Fixed
- Added `${assets_root}` launch variable substitution in `OfflineProfile::command` so Minecraft 1.21.1 finds its asset index (`17.json`), game sounds, music, and icons instead of passing literal `${assets_root}` to `--assetsDir`.

## [0.1.4] - 2026-12-07

### Added (invite-first + visual library + setup sharing; no new gameplay features)
- **Quick world actions on Play + Friends**: **Share World** / **Join Invite**, paste a `nebula1:` code, join from a Friends world invite; shows **world name**, **invited username**, **connection status** (`Direct`/`Relayed`/`Disconnected`); clear recovery hints for **username mismatch**, **revoked invite**, **host stopped sharing**; reuses existing Iroh private-world flow. `WorldPage::share` / `share_invite` / `begin_join` / `show_quick`, `QuickAction`, `recovery_hint`. Real world name passed in friend invites (no longer hard-coded `"world"`).
- **Installed library** (`src/library.rs`): visual card per setup (base + modpacks) with artwork, Minecraft version, loader, **Play**, **favorite**, **per-setup RAM** (GB shown, MB stored, 0.5 GB step, min 2, ~75% max, recommended 4 GB, applied at launch incl. packs), **Saves** / **Logs**; `Profile::setups: BTreeMap<String, SetupPrefs>`; isolation unchanged.
- **Modrinth project details** in-app: `content::ProjectDetails`, `project_details`, `compatible_versions`; screenshots + compatible versions + required dependencies; **Details** button; **always-applied required deps** unchanged.
- **Setup sharing.** Share a `*.nebula-setup` manifest from the selected offline Fabric setup for Minecraft 1.21.1. The import preview names the destination and lists exact Modrinth versions, required dependencies, and missing local JARs. Manifests carry mod metadata only. Existing unlisted mods stay installed.

### Fixed
- Installing Modrinth or local `.mrpack` modpacks now supports system-installed Java 21 paths outside Nebula's data directory instead of failing with `prefix not found`.
- Applying a shared setup prepares and checks every required download before changing the live mods or index. Previewing or canceling an import leaves the previous backup in place. After a successful apply, **Restore previous setup** restores the mods and index together. Launch, content operations, and restore are disabled during apply.
- Release versions sort after their own prereleases when Nebula checks for updates.

### Candidate verification
- The Linux suite passed 34 tests and all three live Modrinth checks passed. The two-profile check verified exact versions, checksum-failure rollback, and restore. The Linux AppImage passed its isolated X11 smoke test in extract-and-run mode. Windows CI produced the x64 NSIS installer and its checksum. Remaining platform checks are in the [QA checklist](docs/QA_CHECKLIST.md). The prior v0.1.3 release covered live two-instance movement, chat, invite revocation, and host stop on one network. Candidate verification does not cover the new quick-action flows or cross-network relay.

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
- **`sha1_smol` note:** Earlier changelog notes listed `sha1_smol` as removed, but it remains in `Cargo.toml` and is used in `src/setup/download.rs` for SHA-1 verification.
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
