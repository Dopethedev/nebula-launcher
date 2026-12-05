# Nebula Launcher

Nebula is an open-source Minecraft: Java Edition **1.21.1** launcher for **Windows and Linux**. Play offline, browse Fabric mods and modpacks from Modrinth, or invite friends to a private world.

[**Download the latest release**](https://github.com/Dopethedev/nebula-launcher/releases/latest) · [Website](https://dopethedev.github.io/nebula-launcher/) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/Dopethedev/nebula-launcher/issues)

![Nebula’s Play screen with installation options, recent worlds, and friends](website/assets/screenshots/play.png)

## Install and play

| Platform | Package | How to start |
| --- | --- | --- |
| Windows 10 or 11 (x64) | `Nebula-Setup-<version>-x64.exe` | Run the installer, then open Nebula from the Start menu. The installer is unsigned and Windows may display an unknown publisher notice. |
| Linux (x86-64) | `Nebula-<version>-x86_64.AppImage` | Mark it executable and run it. Use `--appimage-extract-and-run` if FUSE is unavailable. |
| Debian or Ubuntu (x86-64) | `Nebula-<version>-x86_64.deb` | Install with your package manager or run `sudo apt install ./Nebula-<version>-x86_64.deb` with the actual filename. |

Download packages and their `SHA256SUMS.txt` from the [release page](https://github.com/Dopethedev/nebula-launcher/releases/latest). Use `sha256sum` on Linux or `Get-FileHash -Algorithm SHA256` in PowerShell to compare a download with the matching entry.

1. Open Nebula and choose an offline username.
2. Choose **Vanilla** for solo play or joining a friend, or **Fabric · World hosting** to install Fabric and the Nebula Companion.
3. Install Minecraft 1.21.1. Nebula verifies the game downloads and sets up Java 21. Use **Play Minecraft** or open a recent world directly from **Play**.

## Mods, modpacks, and existing worlds

- **Mods & Modpacks** installs compatible Fabric content from Modrinth and supports local `.jar` and `.mrpack` files. Installed modpacks use separate game folders.
- **Import existing Minecraft** copies worlds, mods, resource packs, shader packs, and selected settings from an existing game or launcher directory. Nebula skips names that already exist at the destination. Select Fabric to use Fabric mods.
- **Installation options** switches the main installation between Vanilla and Fabric or runs **Repair installation** to verify and replace damaged managed files. **Settings → Prism Launcher** can use an existing Prism instance and its selected account.

## Play with friends

1. On the host machine, open a single-player world in Nebula’s Fabric edition with the Companion installed. In Minecraft, choose **Esc → Open to LAN → Start LAN World**.
2. In Nebula, open **Worlds** and choose **Host world**. Send the invite through **Friends** or select a contact to copy an invite code. Keep Minecraft and Nebula open.
3. On the guest machine, use the exact offline username the host invited. Open **Worlds**, paste the code, and choose **Join world**. Guests can use Vanilla 1.21.1.

A fresh invite replaces the previous one for that friend. Revoking an invite blocks new connections, and **Stop sharing** ends the session. Nebula attempts a direct encrypted connection and can use Iroh’s public relay when needed. The guest can see which route is in use.

## Build and contribute

Nebula uses Rust and egui/eframe. Run `cargo run --locked` from the repository root. See [building and packaging](docs/BUILDING.md) for prerequisites, platform packages, and the release workflow, or the [QA checklist](QA_CHECKLIST.md) for manual verification.

For a bug report, include the Nebula version, operating system, steps to reproduce, and relevant launcher logs. Use **Open logs folder** to find them. If a game install is damaged, try **Repair installation** in **Installation options**.

## License

Nebula is released under the [MIT License](LICENSE). See [third-party notices](THIRD_PARTY_LICENSES) for dependencies and fonts.

Nebula Launcher is an unofficial project independent of Mojang and Microsoft. Minecraft is a trademark of Mojang AB. Nebula downloads the game files from Mojang at runtime.
