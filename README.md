<div align="center">

<img src="assets/app-icon.png" alt="Nebula Launcher" width="96" />

# Nebula Launcher

**A fast, open-source Minecraft: Java Edition launcher written in Rust — with a crisp pixel-art UI, 8 themes, 1-click low-end PC optimization, offline profiles & custom skins, Modrinth modpacks, and private P2P co-op worlds.**

<p>
  <a href="https://github.com/Dopethedev/nebula-launcher/releases/latest"><img src="https://img.shields.io/github/v/release/Dopethedev/nebula-launcher?style=for-the-badge&color=5e6ad2&labelColor=0d1117" alt="Latest Release" /></a>
  <a href="https://github.com/Dopethedev/nebula-launcher/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Dopethedev/nebula-launcher/ci.yml?branch=main&style=for-the-badge&label=CI&labelColor=0d1117" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-5e6ad2?style=for-the-badge&labelColor=0d1117" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/Platforms-Windows%20%7C%20Linux-lightgrey?style=for-the-badge&labelColor=0d1117" alt="Windows and Linux" />
  <a href="https://dopethedev.github.io/nebula-launcher/"><img src="https://img.shields.io/badge/Website-Live-5e6ad2?style=for-the-badge&labelColor=0d1117" alt="Website" /></a>
</p>

<p>
  <strong><a href="#download">⬇ Download from GitHub</a></strong> ·
  <a href="https://dopethedev.github.io/nebula-launcher/">Official Website</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#features">Features</a> ·
  <a href="#build-from-source">Build from Source</a>
</p>

</div>

> **Not an official Minecraft product.** Nebula is not approved by or associated with Mojang or Microsoft. `Minecraft` is a trademark of Mojang AB. Game files and Java runtimes are downloaded directly from Mojang / Adoptium at runtime and are never bundled.

---

## Download

You can download directly from **GitHub Releases** below (no website required), or visit the **[official Nebula website](https://dopethedev.github.io/nebula-launcher/)** (which links to these exact same GitHub release files).

| Platform | Direct GitHub Download (`v0.1.22`) | Install Notes |
| :--- | :--- | :--- |
| **Windows 10 / 11 (x64)** | **[Nebula-Setup-0.1.22-x64.exe](https://github.com/Dopethedev/nebula-launcher/releases/download/v0.1.22/Nebula-Setup-0.1.22-x64.exe)** | Per-user installer (no admin required). Currently unsigned, so SmartScreen may prompt — verify the hash below, then click **More info → Run anyway**. |
| **Linux (AppImage, x86_64)** | **[Nebula-0.1.22-x86_64.AppImage](https://github.com/Dopethedev/nebula-launcher/releases/download/v0.1.22/Nebula-0.1.22-x86_64.AppImage)** | `chmod +x Nebula-0.1.22-x86_64.AppImage && ./Nebula-0.1.22-x86_64.AppImage` |
| **Linux (Debian / Ubuntu, x86_64)** | **[Nebula-0.1.22-x86_64.deb](https://github.com/Dopethedev/nebula-launcher/releases/download/v0.1.22/Nebula-0.1.22-x86_64.deb)** | `sudo apt install ./Nebula-0.1.22-x86_64.deb` |
| **Checksums & Signature** | **[SHA256SUMS.txt](https://github.com/Dopethedev/nebula-launcher/releases/download/v0.1.22/SHA256SUMS.txt)** · **[SHA256SUMS.txt.sig](https://github.com/Dopethedev/nebula-launcher/releases/download/v0.1.22/SHA256SUMS.txt.sig)** | Compare with `Get-FileHash <file> -Algorithm SHA256` (Windows) or `sha256sum <file>` (Linux). |

Always want the newest build? Grab it from **[github.com/Dopethedev/nebula-launcher/releases/latest](https://github.com/Dopethedev/nebula-launcher/releases/latest)**, or inspect every release asset and build run under **[Actions](https://github.com/Dopethedev/nebula-launcher/actions)**.

### Why Nebula? (vs port forwarding, Prism, and e4mc)
There are already great tools in the Minecraft community (**Prism Launcher**, **Modrinth App**, **e4mc**, **Essential**), and if you have router access + a public IP, plain port forwarding works great too. Nebula exists as a single, simple desktop app when you want everything wired together without extra setup:

| Need | Port forwarding | Prism + e4mc | Nebula Launcher |
| :--- | :---: | :---: | :---: |
| Works behind **CGNAT / dorm / locked Wi-Fi** | No | Yes (relay mod) | **Yes (encrypted Iroh P2P + relay fallback)** |
| No extra mod setup per game version | N/A | Manual | **Built into the launcher** |
| Friend Codes, chat, Kick / Lock & `F8` overlay | No | No | **Built in** |
| 1-click low-end PC FPS stack + tuned JVM flags | Manual | Manual | **Built in** |
| Headless Dedicated Server Mode (10–20+ players) | Manual | Manual | **Built in (loopback-only behind Iroh)** |

### Network connections (what Nebula talks to)
Nebula only connects to the services needed for the feature you use — **no telemetry, no ads, no analytics**:
- **Mojang / Adoptium** — official Minecraft files and Java runtimes
- **Fabric / Quilt / Forge / NeoForge Maven** — mod loader metadata and libraries
- **Modrinth** (`api.modrinth.com`, `cdn.modrinth.com`) — browsing and downloading mods/packs
- **Iroh P2P relays** — only when you turn on **Friends** or share/join a private world
- **GitHub Releases** — optional update checks (verified with SHA-256 + Ed25519 signature)
- **`mclo.gs`** — only when you click **Upload to mclo.gs** (sensitive tokens redacted automatically)

### Why you can verify & trust it
- **100% open source (MIT)** — every line of Rust and Java lives in this repository.
- **Built transparently on GitHub Actions** — installers are compiled in CI with Sigstore build provenance attestations, not uploaded from a random PC.
- **Signed updates** — built-in updater verifies both `SHA256SUMS.txt` and Ed25519 signature (`SHA256SUMS.txt.sig`) before launching an update.
- **Honest about how it was built** — Nebula was built with AI-assisted development, then tested end-to-end across Linux and Windows CI (`cargo fmt`, `clippy -D warnings`, `cargo-deny`, unit tests, and headless startup smoke tests). Prefer not to run prebuilt binaries? [Build it from source](#build-from-source) with `cargo run --locked`.

---

## Screenshots

| Play (`Obsidian`) | Mods & Modpacks (`Ender`) |
| :---: | :---: |
| ![Play](docs/screenshots/play.png) | ![Mods](docs/screenshots/mods.png) |

| Worlds (`Nether`) | Friends (`Twilight`) |
| :---: | :---: |
| ![Worlds](docs/screenshots/worlds.png) | ![Friends](docs/screenshots/friends.png) |

<p align="center">
  <strong>Settings &amp; 8 Themes (<code>Smash</code>)</strong><br />
  <img src="docs/screenshots/settings.png" alt="Settings showing 8 themes" width="90%" />
</p>

---

## Features

- **Pixel-art UI & 8 handcrafted themes:** Switch live between **Obsidian**, **Smash**, **Ender**, **Nether**, **Moss**, **Twilight**, **OLED Black**, and **Paper** (light mode), plus **Pixel Sharp / Modern Soft** corners, custom accent overrides, and smooth animations (`Reduce motion` supported).
- **1-click Low-End PC optimization:** Installs a curated performance stack (Fabric API, Sodium, Lithium, FerriteCore, Entity Culling, ModernFix, and more), applies low-end `options.txt` defaults, and picks safe JVM flags (`Auto` selects G1GC or Java 21+ Generational ZGC automatically — never crashes older Java runtimes).
- **Private P2P worlds (no port forwarding):** Share single-player LAN worlds directly with friends over encrypted **Iroh** P2P tunnels with relay fallback, Friend Codes, chat, Kick/Lock/Unlock controls, and an **`F8` Nebula Social** overlay in Fabric/Quilt `1.21.1`.
- **Dedicated Server Mode (10–20+ players):** One-click headless Fabric server (`nogui`) bound strictly to `127.0.0.1` behind Nebula's encrypted Iroh tunnel, with version tracking and server-side optimization mods.
- **All-loader Modrinth browser & `.mrpack` packs:** Browse, install, update, toggle, lock, and export mods, modpacks, resource packs, shaders, and data packs across **Vanilla, Fabric, Quilt, Forge, and NeoForge**.
- **Isolated instances & shared mod cache:** Every instance and modpack keeps its own worlds, mods, RAM limit, JVM args, and wrapper command (`gamemoderun`, `mangohud`) without touching `.minecraft`. Shared JARs are hardlinked from a SHA-512 cache to save disk space.
- **Offline profiles & custom skins:** Create and switch multiple offline accounts — wear custom `64×64` / `64×32` PNG skins (Classic or Slim) visible in-game and synced to friends over P2P. *(Optional Microsoft login is available via feature flag.)*
- **Backups, setup sharing & crash diagnostics:** Rolling zip world backups, `.nebula-setup` mod list sharing with rollback safety, live game console with semantic log filters, and automatic token-redacted `mclo.gs` crash uploads.

---

## Quick start

1. Download and launch **Nebula Launcher** from **[GitHub Releases](https://github.com/Dopethedev/nebula-launcher/releases/latest)**.
2. Enter an offline Minecraft username (no account required).
3. Pick **Vanilla** or **Fabric** (for mods and world hosting).
4. Click **Install Minecraft 1.21.1** — Nebula downloads the game and the matching Java runtime automatically.
5. Click **Play** (and optionally enable **Low-End preset** inside **Mods & Modpacks** if you're on an older PC).

---

## Host & join a private world

### Host
1. Launch Minecraft and open your single-player world (**Esc → Open to LAN → Start LAN World**).
2. In Nebula, turn on **Auto-host** (or click **Host world** on the **Worlds** tab).
3. Invite a friend directly from **Friends**, or copy a `nebula1:` invite code for their exact username.

### Join
1. Make sure your offline username matches the exact name the host invited (and differs from the host's).
2. Close any already-running Minecraft window.
3. Paste the `nebula1:` invite code on **Play** or **Worlds** (or accept the live invite in **Invites**).

The status bar shows whether you are connected **Direct** or **Relayed**, along with ping.

---

## Troubleshooting

- **Username mismatch when joining:** Match your offline username to the exact name the host invited.
- **Invite stopped working:** Ask the host for a fresh invite (old codes expire when revoked or replaced).
- **Broken files or bad mod:** Open **Installation options → Repair installation** (or check the **Console** tab for redacted crash diagnostics).
- **Where are my files and logs?**
  - **Linux:** `$XDG_DATA_HOME/nebulalauncher` (default `~/.local/share/nebulalauncher`)
  - **Windows:** `%APPDATA%\nebulalauncher`

---

## Build from source

Requires stable **Rust** (`rustfmt` and `clippy` components):

```sh
git clone https://github.com/Dopethedev/nebula-launcher.git
cd nebula-launcher
cargo run --locked
```

Run checks:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo deny check   # optional locally; runs in CI (requires cargo-deny)
```

Guides: **[Building & Packaging](docs/BUILDING.md)** · **[Windows Build Notes](docs/WINDOWS.md)** · **[Changelog](CHANGELOG.md)** · **[QA Checklist](docs/QA_CHECKLIST.md)** · **[Security Audit](docs/AUDIT.md)**

---

## Project layout

```text
nebula-launcher/
├── src/            # Rust desktop app (egui/eframe, themes, installer, Modrinth, Iroh P2P)
├── tests/          # Headless startup smoke integration test
├── companion/      # Fabric companion mod (Java 21) for private world hosting & F8 overlay
├── skin-agent/     # Lightweight Java agent for offline skins
├── assets/         # App icons, fonts, and embedded pixel-art banners/thumbnails
├── scripts/        # Linux & Windows packaging scripts
├── website/        # Static landing page (auto-deployed to GitHub Pages)
└── docs/           # Build guides, screenshots, QA checklist, and security audit
```

---

## License

Released under the **[MIT License](LICENSE)**.
See **[NOTICE](NOTICE)** for Minecraft/Mojang trademark notes and **[THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES)** for dependency and font licenses.
