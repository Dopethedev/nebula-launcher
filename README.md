<div align="center">

<img src="assets/app-icon.png" alt="Nebula Launcher" width="96" />

# Nebula Launcher

**A fast, open-source Minecraft: Java Edition launcher for Linux and Windows — with offline profiles, custom skins, Modrinth modpacks, and private P2P world invites.**

<p>
  <a href="https://github.com/Dopethedev/nebula-launcher/releases/latest"><img src="https://img.shields.io/github/v/release/Dopethedev/nebula-launcher?style=for-the-badge&color=4fe3ff&labelColor=0d1117" alt="Latest Release" /></a>
  <a href="https://github.com/Dopethedev/nebula-launcher/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/Dopethedev/nebula-launcher/ci.yml?branch=main&style=for-the-badge&label=CI&labelColor=0d1117" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-4fe3ff?style=for-the-badge&labelColor=0d1117" alt="MIT License" /></a>
  <img src="https://img.shields.io/badge/Platforms-Linux%20%7C%20Windows-lightgrey?style=for-the-badge&labelColor=0d1117" alt="Linux and Windows" />
  <a href="https://dopethedev.github.io/nebula-launcher/"><img src="https://img.shields.io/badge/Website-Live-4fe3ff?style=for-the-badge&labelColor=0d1117" alt="Website" /></a>
</p>

</div>

> **Not an official Minecraft product.** Nebula is not approved by or associated with Mojang or Microsoft. `Minecraft` is a trademark of Mojang AB. Game files are downloaded directly from Mojang's official servers at runtime and are never bundled.

---

## Download

Get the latest installer from the **[Releases page](https://github.com/Dopethedev/nebula-launcher/releases/latest)** or the **[Nebula website](https://dopethedev.github.io/nebula-launcher/)**.

- **Windows 10 / 11:** `Nebula-Setup-<version>-x64.exe`
  - Installs for your user account (no admin rights needed) and adds Start Menu + Desktop shortcuts.
  - Because the installer is not code-signed yet, Windows SmartScreen may show a warning — click **More info → Run anyway**.
- **Linux (x86_64):** `Nebula-<version>-x86_64.deb` (Ubuntu/Debian) or `Nebula-<version>-x86_64.AppImage` (any distro)
  - `.deb`: `sudo apt install ./Nebula-<version>-x86_64.deb`
  - `.AppImage`: `chmod +x Nebula-<version>-x86_64.AppImage && ./Nebula-<version>-x86_64.AppImage`
- **Checksums:** Every release includes `SHA256SUMS.txt` so you can verify your download.

---

## Features

- **Simple setup:** Downloads Minecraft (1.21.1 by default, plus any version via `.mrpack` modpacks) and Java 21 automatically, with file verification and one-click repair.
- **Offline profiles & custom skins:** Create and switch between multiple offline profiles — no sign-in required. Render custom `64×64` / `64×32` PNG skins (Classic or Slim) in-game and sync them with friends over P2P. (Optional Microsoft login is off by default.)
- **Private world invites & in-game overlay:** Share your single-player LAN world with friends over an encrypted peer-to-peer connection (powered by Iroh) with automatic relay fallback, host controls (Kick, Lock/Unlock), and an **`F8` Nebula Social** overlay in Fabric/Quilt `1.21.1`.
- **Built-in Modrinth browser & data packs:** Search and install mods and `.mrpack` modpacks across Vanilla, Fabric, Quilt, Forge, and NeoForge, manage per-world data packs, check/apply updates, and export `.mrpack` packs.
- **Isolated setups & shared mod cache:** Each modpack or installation keeps its own worlds, mods, settings, RAM limit, and optional wrapper command (e.g. `gamemoderun`, `mangohud`) so your existing `.minecraft` folder is never touched. Shared Modrinth JARs are hardlinked from a SHA-512 cache to save disk space.
- **World backups & setup sharing:** Create/restore zip backups of `saves/<world>`, upload redacted logs to `mclo.gs`, and export/import lightweight `.nebula-setup` manifests (or auto-sync host mods when joining a friend's invite, with confirmation for custom JARs and rollback on failure).
- **Verified updates & polish:** Checks GitHub Releases with SHA-256 and Ed25519 signature verification (`SHA256SUMS.txt.sig`) before launching an update, plus an optional skippable cosmic opening animation.

---

## Screenshots

| Play | Friends |
| :---: | :---: |
| ![Play](docs/screenshots/play.png) | ![Friends](docs/screenshots/friends.png) |

| Mods | Worlds |
| :---: | :---: |
| ![Mods](docs/screenshots/mods.png) | ![Worlds](docs/screenshots/worlds.png) |

<details>
<summary>More screenshots (Settings)</summary>

![Settings](docs/screenshots/settings.png)

</details>

---

## Quick start

1. Open **Nebula Launcher** and go to the **Play** tab.
2. Enter an offline Minecraft username.
3. Pick **Vanilla** (for solo play or joining a friend) or **Fabric · World hosting** (if you want mods or want to host worlds).
4. Click **Install Minecraft 1.21.1** — Nebula sets up the game and Java 21 for you.
5. Click **Play Minecraft** (or click **Play** on any recent world card to jump straight in).

> Need to switch between Vanilla and Fabric later, or fix broken files? Open **Installation options** on the **Play** tab and pick **Repair installation**.

---

## Host a world

Hosting supports **Fabric / Quilt 1.21.1 + Nebula Companion** (included automatically) as well as **game-log LAN detection & auto-host** on Vanilla, Forge, NeoForge, Quilt, and other versions. Your friends only need a matching Minecraft version/loader (or can click **Sync & Join** on a friend invite).

1. Launch your single-player world using Nebula's **Fabric** edition.
2. Inside Minecraft, open the pause menu and click **Open to LAN → Start LAN World**.
3. In Nebula, click **Share World** (on **Play**, **Worlds**, or **Friends**).
4. Send a world invite to a friend on **Friends**, or copy a `nebula1:` invite code for their exact Minecraft username.
5. Keep both Minecraft and Nebula open while playing. Click **Stop sharing** whenever you want to end the session.

## Join a world

1. Make sure your offline username matches the exact name the host invited (and differs from the host's username).
2. Close any already-running Minecraft window.
3. Click **Join Invite** (on **Play**, **Worlds**, or **Friends**), paste the `nebula1:` code (or accept the friend invite), and click **Join world**.

The status bar shows whether you are connected directly (`Direct`) or through a relay (`Relayed`), along with ping.

---

## Modpacks & sharing setups

- **Installed library:** Every setup (your main install + each modpack) appears as its own card on **Play** with per-setup RAM settings (0.5 GB steps, 4 GB recommended) and quick buttons for **Saves** and **Logs**.
- **Export / Import setup:** In **Mods & Modpacks**, **Export setup** saves a small `.nebula-setup` file listing Modrinth mod IDs (no JARs, saves, or private data). When a friend imports it, Nebula previews all changes first and lets you click **Restore previous setup** if you want to undo.

---

## Troubleshooting

- **Username mismatch when joining:** Check **Settings → Offline username** and make sure it matches the exact name the host invited.
- **Invite stopped working:** Ask the host to copy a fresh invite (old codes stop working once revoked or replaced). If the host closed their world, they need to open it to LAN and share again.
- **Broken game files or bad mods:** Run **Installation options → Repair installation** to re-check and replace damaged files.
- **No internet:** Installed offline games work without internet; world sharing and Modrinth downloads require a network connection.
- **Where are my files and logs?**
  - **Linux:** `$XDG_DATA_HOME/nebulalauncher` (default `~/.local/share/nebulalauncher`)
  - **Windows:** `%APPDATA%\nebulalauncher`
  - Click **Open logs folder** inside the app to view crash and launcher logs.

---

## Build from source

Requires stable **Rust** (`rustfmt` and `clippy` components):

```sh
cargo run --locked
```

Run checks before committing:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny check   # optional locally; runs in CI (requires cargo-deny)
```

For installers (`.deb`, `.AppImage`, `.exe`), Java companion / skin-agent builds, and release signing, see:
- **[Building & Packaging Guide](docs/BUILDING.md)**
- **[Windows Build Notes](docs/WINDOWS.md)**
- **[Changelog](CHANGELOG.md)**
- **[QA Checklist](docs/QA_CHECKLIST.md)**
- **[Quality Audit](docs/AUDIT.md)**

---

## Project layout

```text
nebula-launcher/
├── src/            # Rust desktop app (egui/eframe, installer, Modrinth, Iroh sharing)
├── tests/          # Integration tests
├── companion/      # Fabric companion mod (Java 21) for private world hosting
├── skin-agent/     # Lightweight Java agent for offline skins
├── assets/         # App icons, fonts, and artwork
├── scripts/        # Linux & Windows packaging scripts
├── website/        # Static landing page (GitHub Pages)
└── docs/           # Build guides, screenshots, QA checklist, and security audit
```

---

## License

Released under the **[MIT License](LICENSE)**.
See **[NOTICE](NOTICE)** for Minecraft/Mojang trademark notes and **[THIRD_PARTY_LICENSES](THIRD_PARTY_LICENSES)** for dependency and font licenses.
