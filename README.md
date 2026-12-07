# Nebula Launcher

Nebula is a Rust desktop launcher for Minecraft Java 1.21.1 with offline
profiles and private world invites. Native egui/eframe. **Linux + Windows.**

> **Nebula is not an official Minecraft product and is not approved by or
> associated with Mojang or Microsoft.** No Mojang/Microsoft logos or assets.
> Minecraft game files are downloaded at runtime from **Mojang's official
> servers**; nothing Mojang ships is bundled or redistributed. `Minecraft` is a
> trademark of Mojang AB.

**License:** MIT (`LICENSE`); **`THIRD_PARTY_LICENSES`** (`cargo-about`, `about.toml`); embedded fonts Inter (`Inter-OFL.txt`), JetBrains Mono (`JetBrainsMono-OFL.txt`, SIL OFL 1.1), `OFL.txt`,`emoji-icon-font-mit-license.txt`; `LICENSE`. **`QA_CHECKLIST.md`.**

## Download
Latest: **https://github.com/Dopethedev/nebula-launcher/releases** (`vX.Y.Z`, `SHA256SUMS.txt`).
- **Windows 10/11:** `Nebula-Setup-<version>-x64.exe`; **Ubuntu/Linux:** `Nebula-<version>-x86_64.deb`, `Nebula-<version>-x86_64.AppImage`. 

## Screenshots
_Headless-rendered on Xvfb; not pixel-verified (no image input)._

![Play](docs/screenshots/play.png)
![Friends](docs/screenshots/friends.png)
![Mods](docs/screenshots/mods.png)
![Worlds](docs/screenshots/worlds.png)
![Settings](docs/screenshots/settings.png)

## Play Minecraft

```sh
cargo run --locked
```

On **Play**, enter an offline Minecraft username. Choose **Vanilla** to play
solo or join a friend. Choose **Fabric · World hosting** to install the Nebula
Companion. Click **Install Minecraft 1.21.1** and wait for **Play Minecraft**.
Nebula downloads and checks the game files and sets up Java 21. Use the Play
button on a recent world to open that save directly.

**Import existing Minecraft** can use an existing game directory, such as
`~/.minecraft` or a launcher's instance folder. Nebula reuses matching files,
downloads missing files, and copies worlds, mods, resource packs, shader packs,
and selected settings into its game directory. It skips names that already
exist at the destination. Choose Fabric to use imported Fabric mods.

For an installed game, expand **Installation options** to switch between
Vanilla and Fabric or run **Repair installation**. The two options use the same
Nebula game directory. Repair verifies managed files and replaces damaged
copies. On Linux the managed game is stored under
`$XDG_DATA_HOME/nebulalauncher/minecraft`, with `~/.local/share` as the default
data location.

**Settings → Prism Launcher** uses an existing Prism instance and its selected
account. Existing manually configured Minecraft profiles can still be edited
under **Settings → Advanced paths**.

## Host a world

1. Play a single-player world in Nebula's Fabric edition. Select
   **Esc → Open to LAN → Start LAN World**.
2. On **Worlds**, choose **Host world** when the world is detected. Use
   **Enter port manually** if you are hosting from a different launcher.
3. Send a world invite on **Friends**, or add your friend's exact Minecraft
   username under **Friends → Saved world addresses**. Select that contact
   on **Worlds** to copy an invite code. Keep Minecraft and Nebula open while
   you play.

## Join a world

Use the offline username the host invited. Paste their code on **Worlds** and
click **Join world**. Vanilla 1.21.1 guests can join with the launcher alone.

A freshly copied invite replaces the previous one for that friend. Revoking an
invite blocks new connections. **Stop sharing** ends the current session for
everyone. Nebula tries a direct encrypted connection and can use Iroh's public
relay if needed. The guest can see which route is in use.

### Quick Share World / Join Invite

**Share World** and **Join Invite** are on **Play** and **Friends**, not only
**Worlds**. With a single-player world open to LAN on a Fabric + Companion
setup, **Share World** starts private sharing in one click. **Join Invite** lets
a guest paste a `nebula1:` code right there, or join straight from a Friends
world invite. The session shows the **world name**, the **invited username**,
and **connection status** (`Direct · N ms` / `Relayed · N ms`, or
`Disconnected`). Recovery is spelled out:

- **Username mismatch:** use the *exact* offline username in the invite
  (Settings → Offline username); host and guest must differ.
- **Revoked invite:** the host can **Revoke invite**; old codes stop working.
  Ask the host to **Copy invite** again.
- **Host stopped sharing / world closed:** the host must reopen the world to
  LAN and **Host world** again, then send a fresh invite.
- **Close any running game** before joining an invite.

**Microsoft sign-in stays optional and off by default.** Offline usernames only.
**Fabric + Companion** is required on the host; **Vanilla 1.21.1** is enough on
the guest. Minecraft game files are downloaded from Mojang at runtime.

### Installed library

**Play** shows an **Installed** library: a visual card per setup (your main
install plus each modpack) with artwork, Minecraft version, loader and a
**Play** button. Each card has a **favorite** star, **per-setup RAM** (0.5 GB
steps, shown in GB, stored in MB; recommended 4 GB; ~75% system max), and
**Saves** / **Logs** shortcuts. Setups stay isolated — worlds, mods and
settings are not shared between cards. Per-setup RAM is remembered.

### Sharing a setup + Modrinth details

**Mods & Modpacks** shows **in-app Modrinth project details**: screenshots,
description, compatible Minecraft 1.21.1 versions, and required dependencies
(always applied on install).

**Share setup** in **Mods & Modpacks** uses the selected offline Fabric
setup for Minecraft 1.21.1. The card shows the selected setup and its game
folder. Select the main installation or an installed Fabric modpack for Play
to change the destination.

**Export setup** writes a `*.nebula-setup` manifest with Modrinth project and
version IDs and the filenames of local JARs. The manifest contains no JARs,
worlds, credentials, or Minecraft game files. **Import setup** previews exact
additions and replacements, including required dependencies, and marks missing
local JARs for manual installation. Unlisted mods stay installed. When you click
**Apply changes**, Nebula downloads and verifies the entire import before updating
the selected setup's mods and index. After a successful apply, use **Restore
previous setup** to recover both from the backup. Saves stay in place.


## Build the Fabric companion

Nebula includes a built copy of the companion. After editing its source, use
Java 21 to rebuild it and refresh the bundled artifact before building Nebula.

```sh
cd companion
./gradlew build
cp build/libs/nebula-companion-0.1.0.jar dist/
```

## Build installers / packages (Phase 5)

Native **cargo-packager** packaging. **Version is read from `Cargo.toml` `version` only** (not duplicated in packaging scripts). Custom Nebula icon from one vector source `assets/app-icon.svg`; **no Mojang/Microsoft logos/assets**. App icon embedded in binary + package: `.ico`, PNG set `assets/icons/app-icon-{16,32,48,64,128,256,512,1024}.png`, `assets/app-icon.ico`, `assets/app-icon.png`. Proper desktop entry `Name=Nebula Launcher`, `Icon=nebula-launcher`, `Categories=Game;`, `Type=Application`, `Terminal=false`. Minecraft game files are never bundled/redistributed; only Mojang servers at runtime.

### Prerequisites
```sh
rustup component add rustfmt clippy
cargo install cargo-packager --locked   # CLI; or `cargo packager` if already installed
```
Windows: Rust MSVC + Visual Studio Build Tools + **NSIS** (cargo-packager `nsis`) or **WiX** (`wix`). Linux: `cargo-packager` downloads `linuxdeploy`/`appimagetool`; output artifacts placed in `dist/`.

### Linux `.deb` + AppImage
```sh
# one-shot (release build + .deb + AppImage + names + list sizes)
sh package.sh

# or explicitly (version from Cargo.toml):
cargo build --release --locked
cargo packager -f deb -r       -o dist    # Nebula-<version>-x86_64.deb
cargo packager -f appimage -r  -o dist    # Nebula-<version>-x86_64.AppImage
```
**Artifact names:** `Nebula-<version>-x86_64.deb`, `Nebula-<version>-x86_64.AppImage` (`Nebula-0.1.0-x86_64.*` now). Install `.deb`: `sudo dpkg -i Nebula-<version>-x86_64.deb` (or `apt install ./...`). Run AppImage: `chmod +x Nebula-<version>-x86_64.AppImage && ./Nebula-<version>-x86_64.AppImage` (or `--appimage-extract-and-run`; FUSE not required). Clean data test: `XDG_DATA_HOME=$(mktemp -d) XDG_CONFIG_HOME=$(mktemp -d) ./Nebula-<version>-x86_64.AppImage`. `.rpm` optional (`cargo packager -f pacman`/`rpm` variants; `.rpm`/Flatpak not built).

### Windows installer `.exe`
```powershell
# on Windows (or CI windows-latest)
cargo build --release --locked
cargo packager -f nsis -r -o dist    # or -f wix for .msi
# -> dist\Nebula-Setup-<version>-x64.exe
```
or `powershell -ExecutionPolicy Bypass -File package.ps1`. **`windows_subsystem = "windows"`** release (no console). NSIS: Start menu + desktop shortcuts + uninstaller; app icon. **Artifact name `Nebula-Setup-<version>-x64.exe`.** Not code-signed. `build-windows.ps1` (Phase 1) still builds `.exe` + `.zip`. Windows `.exe` produced on Windows/CI; not created on Linux here. Phase 6 CI publishes artifacts.

### Checks
```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked
```

**Not an official Minecraft product; not approved by or associated with Mojang or Microsoft.**

## Create a release (Phase 6)

Release workflow `.github/workflows/release.yml` (separate from `ci.yml`). **Triggers on version tag `vX.Y.Z` e.g. `v0.1.0`.** `permissions: contents: write`. **Runs tests first** (`cargo fmt --check`, `clippy -D warnings`, `test --locked`, `build --locked --release`) on **`windows-latest` + `ubuntu-latest`**; then builds **Windows NSIS `.exe` on `windows-latest`**, **Linux `.deb` + AppImage on `ubuntu-latest`**; `cargo-packager`; **SHA-256** (`sha256sum` / `Get-FileHash -Algorithm SHA256`) `SHA256SUMS*.txt` → combined `SHA256SUMS.txt`; **publishes GitHub Release** (`softprops/action-gh-release`, `generate_release_notes`, `fail_on_unmatched_files`). **Cargo cached** (`Swatinem/rust-cache@v2`). Version from Cargo.toml + tag.

### Exact steps
```sh
# 1. commit everything (incl. RELEASE_PROGRESS / README); version in Cargo.toml
git add -A
git commit -m "Release v0.1.0"

# 2. create + push annotated tag matching vX.Y.Z (version in Cargo.toml should match)
git tag -a v0.1.0 -m "Nebula Launcher 0.1.0"
git push origin main            # or your branch; push the commit
git push origin v0.1.0          # triggers .github/workflows/release.yml
```
Workflow then: `test` (windows+ubuntu) → `build-windows` + `build-linux` → `publish`. Release page `…/releases/tag/v0.1.0` gets:
- `Nebula-Setup-0.1.0-x64.exe`
- `Nebula-0.1.0-x86_64.deb`
- `Nebula-0.1.0-x86_64.AppImage`
- `SHA256SUMS.txt`

### Download + test the Windows installer from the Release page
1. Open your repo **Releases** → `Nebula v0.1.0` → **Assets**. 
2. Download **`Nebula-Setup-0.1.0-x64.exe`** (replace `0.1.0` with your version; GitHub owner/repo = yours). 
3. **Verify SHA-256** (recommended): also download `SHA256SUMS.txt`; PowerShell `Get-FileHash .\Nebula-Setup-0.1.0-x64.exe -Algorithm SHA256` (or `certutil -hashfile Nebula-Setup-0.1.0-x64.exe SHA256`) and compare to the `Nebula-Setup-0.1.0-x64.exe` line. 
4. **Run** it. It's **not code-signed**; Windows SmartScreen may warn **"Unknown publisher"** → **More info → Run anyway**. `installer-mode=currentUser` (no admin needed); NSIS adds **Start menu + desktop shortcuts** + **uninstaller** + app icon. 
5. Launch **Nebula Launcher**. First run: offline username → RAM → game dir → install Minecraft 1.21.1 + **Java 21** (auto, Mojang, checksum) → "You're ready to play". No Mojang account needed; no Minecraft files are in the installer. **Uninstall** via Settings→Apps or the Start menu uninstaller. Data `%APPDATA%\nebulalauncher`. **Test clean**: uninstall, delete `%APPDATA%\nebulalauncher`, reinstall. Windows 10/11 (Phase 8 QA). 
6. **Friends test needs two internet connections** (direct + optional public relay); offline profile works without. 

**Not an official Minecraft product; not approved by or associated with Mojang or Microsoft.**

## Install per OS
### Windows 10 / 11
Download `Nebula-Setup-<version>-x64.exe`; verify `SHA256SUMS.txt`; run; `currentUser` no admin; Start menu + desktop; uninstall. SmartScreen `More info→Run anyway` (not signed). `windows_subsystem=windows`. Data `%APPDATA%\nebulalauncher`, `%LOCALAPPDATA%\...`. `windows-latest` CI. See `WINDOWS.md`, `build-windows.ps1`, `package.ps1`. **`microsoft_login`** optional Cargo feature (default off).
### Ubuntu / Linux
`.deb` `sudo dpkg -i ...` / `apt install ./...`; or AppImage. `XDG`. `open_folder`. `dpkg`. 
### Build from source
```sh
rustup component add rustfmt clippy
cargo build --locked            # debug
cargo build --release --locked  # release
cargo run --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
# packaging: cargo install cargo-packager --locked; sh package.sh; see `## Build installers / packages (Phase 5)`
# `microsoft_login`: cargo build --features microsoft_login ...
```
Windows `cargo packager -f nsis -r`. 

## Troubleshooting
- **No internet / timeout:** `preflight`; `Retry`; offline installed game works; Friends needs network + optional relay. 
- **Java:** auto Java 21 (Mojang) + detect; `Java path override`; `JAVA_HOME`. 
- **Missing/damaged game files / bad mods:** **Repair installation**; hash re-download; readable error + game log. 
- **Cancelled/corrupted downloads:** no partial; `Retry`. 
- **Logs:** `Open logs folder`; `paths::logs_dir()`; `tracing` rotating; `crash-*.txt`; `Copy details`. 
- **Second instance:** "Nebula is already running". 
- **Real saves:** Nebula uses isolated dirs; `.minecraft` not overwritten. 
- **Update:** `SHA256SUMS.txt`; `check_for_updates`. 
- **Friends two connections.** `microsoft_login`. 
**QA:** `QA_CHECKLIST.md`.
