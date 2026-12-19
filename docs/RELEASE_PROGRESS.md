# Nebula Launcher — Release Progress (Historical `v0.1.0` Log)

> **Archived `v0.1.0` implementation log.** Kept for historical context only. Many details below are superseded at `v0.1.15` (for example: current builds embed `Inter` / `JetBrains Mono` fonts and `hero-solar-flare.jpg`, run `cargo-deny` + reproducible JAR checks in GitHub Actions, sign releases with Ed25519 + Sigstore provenance, and auto-deploy `website/` to `gh-pages`). See [CHANGELOG.md](../CHANGELOG.md) and [BUILDING.md](BUILDING.md) for current state.

Phased plan from the user; one phase at a time. After each phase run
`cargo fmt --check`, `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`,
`cargo build --locked`, and record results here. **Stops for `continue`.**

## Phase 1 — Make it truly cross-platform ✅ (implemented; checks green)

### Cross-platform paths
- Added **`dirs = "6"`**. New `src/paths.rs` centralizes all app-owned locations:
  - `data_dir()` → `dirs::data_dir()/nebulalauncher` (profile `app.ron`, `minecraft`, `friends`, scratch)
  - `config_dir()` → `dirs::config_dir()/nebulalauncher` (eframe `app.ron` persistence)
  - `cache_dir()` → `dirs::cache_dir()/nebulalauncher`, `temp_dir()` → `cache/tmp`
  - `logs_dir()` → `data_dir()/logs` (created at startup; used in Phase 4)
  - `minecraft_dir()`, `friends_dir()`, `app_state_file()`, `instance_lock_file()`
  - per-OS resolution (Linux XDG, Windows `%APPDATA%`/`%LOCALAPPDATA%`, macOS `~/Library`); no `dirs`-unsafe fallback to a hard-coded home.
- **Removed every hard-coded Linux/home path.** No `$HOME`/`%APPDATA%` env reads, no `/home`, `/tmp`, `/usr`, `~/.local/share`, `.nebula-friends`. The only `.minecraft`/`Library/Application Support/minecraft` references are **detecting Mojang's own existing install** via `dirs::home_dir()`/`dirs::data_dir()` (`suggested_install`), not app-owned paths. Temp staging uses `tempfile` (same-dir / cache), not `/tmp`.
- **eframe** now uses `persistence_path = paths::app_state_file()`, `app_name = paths::APP_NAME`, no `eframe::storage_dir` hard-coding. `mods`/`minecraft` + `friends` use `paths::*`. Creates data/config/cache/temp/logs dirs at startup.
- Removed `friends::Identity::storage_path`; use `paths::friends_dir()`.

### OS differences
- **Classpath separator**: `std::env::join_paths` (`;` Windows / `:` Unix); no hard-coded `:`.
- **Native library folders**: `nebula-natives`, `java.library.path`, `org.lwjgl.system.SharedLibraryExtractPath`, per-OS library `applies()` rules (`osx`/`windows`/`linux`, `env::consts::ARCH`); natives dir created.
- **Path separators**: `Path::join`, `PathBuf`, `OsString`; `displayable()`; no `/`-joined app paths.
- **Executable names**: `paths::exe_name` (`.exe` on Windows). `java`→`java.exe`, `prismlauncher`→`prismlauncher.exe`, Mojang runtime `bin/java.exe`, `cfg!(windows)` `flatpak` only on Linux; `cfg(macos)` `jre.bundle`, `-XstartOnFirstThread`.
- **File permissions**: identity key `0600` behind `#[cfg(unix)]`; Windows equivalent `#[cfg(windows)]` clear `readonly` (NTFS user-scoped ACL); Windows `rename` removes stale target; `tempfile::persist` replace; no Unix-only `PermissionsExt` on Windows.
- `tempfile` staging `NamedTempFile::new_in`, `tempdir_in`, `persist`, `persist_noclobber`, `hard_link` unchanged/cross-platform.

### Windows GUI app
- `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]` already; **no console window in release on Windows**. (`not(debug_assertions)` = release.) rfd native dialog for second-instance; no console `eprintln` reliance on Windows release.

### HiDPI + fonts
- No forced `zoom_factor`/`pixels_per_point=1`; egui/eframe/winit use OS scale factor; logical sizes; fonts re-rasterized at scale. **Embedded fonts in binary** `theme::install_fonts`: `include_bytes!` Ubuntu-Light (proportional), Hack (monospace), NotoEmoji + emoji-icon-font (fallbacks), keep egui built-ins. eframe `default_fonts` retained. 
- **Hero image already embedded** `include_bytes!("../assets/hero-blackhole.jpg")` (`background.rs`, `image::load_from_memory`, procedural fallback). **App icon embedded** `include_bytes!("../assets/app-icon.png")` → `egui::IconData`; custom Nebula icon, **no Mojang/Microsoft art**.

### Single instance
- `acquire_single_instance()`: `OpenOptions` + `std::fs::File::try_lock()` (cross-platform advisory lock) on `paths::instance_lock_file()`; second instance shows native `rfd::MessageDialog` with **"Nebula is already running"** and exits; lock held for process lifetime. (`File::try_lock` stable; maps `WouldBlock`.)

### Tests added
- `paths::tests`: dirs non-empty + `APP_DIR`, `exe_name`, (windows) separators. 
- `friends::identity` tests still pass. No `#![allow(dead_code)]`.

### Checks (this phase, this machine)
- `cargo fmt --check` ✅
- `cargo test --locked` ✅ **12 passed, 0 failed, 2 ignored** (was 10; +2 paths tests; ignored = real-network `real_modrinth_*`)
- `cargo clippy --locked --all-targets -- -D warnings` ✅
- `cargo build --locked` ✅

### Honest limitations
- **Not built/tested on a real Windows machine** in this Linux env (no `rustup`, no Windows `std`, no MSVC/mingw; no `cargo check --target x86_64-pc-windows-msvc`). Windows attributes + `#[cfg(windows)]` code paths are code-reviewed, not compiled here. Phase 6 CI on `windows-latest` will verify.
- Can't visually verify HiDPI/font rendering; no image input. OS scaling left to egui.
- `dirs::*` return `Option`; fallback is `current_dir`/`.`, never a hard-coded home. Single-instance advisory lock requires a writable data dir.


## Phase 1.5 — minimal CI (added on request)
- **`.github/workflows/ci.yml`**: on `push` + `pull_request`, matrix `ubuntu-latest` + `windows-latest`; `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, `cargo build --locked --release`; `dtolnay/rust-toolchain@stable` + `Swatinem/rust-cache@v2`. **Windows tests run on a real `windows-latest` runner, not guessed.** (Didn't run GitHub Actions locally.)

## Phase 2 — Java & game files that just work ✅ (implemented; checks green)

### Java
- **Detect suitable Java first**: `setup::runtime::ensure_java`. Checks `JAVA_HOME/bin/java[.exe]` then `PATH`, runs `java -version`, parses major (`21`, `1.8`, `17`, `openjdk`, `java`). If `major >= required`, uses it. Only then downloads.
- **Automatic runtime, verified, progress**: `install_java` = Mojang official Java runtime (`piston-meta.mojang.com` `java-runtime` `all.json`, `component` from `java_version`, `java_version.major` added `#[serde(default)]`; Mojang `java-runtime-delta` for 1.21.1). Runtime manifest `get_verified_metadata` (SHA-1) + `RemoteFile::verify` + `download_files` verify; `executable`; symlinks resolved + confined; `progress`. Installed into **data folder** `minecraft/runtime/<sha1>`, `bin/java[.exe]`. User still need not install Java. (Adoptium Temurin not used; Mojang runtime chosen.)
- `offline.java` override retained; managed install activates downloaded/detected java.

### Minecraft game files
- **Only Mojang official servers; never bundle/redistribute**: download host allowlist `piston-meta.mojang.com`, `piston-data.mojang.com`, `libraries.minecraft.net`, `resources.download.minecraft.net`, `meta.fabricmc.net`, `maven.fabricmc.net`, `https`, no redirect escape; `get_verified_metadata`, SHA-1 `verify`, re-download on mismatch; assets from `resources.download.minecraft.net`; `version_manifest_v2`. Nothing Mojang ships in repo/dist; `.minecraft` only read for import. Nebula companion `.jar` is ours.

### Microsoft account sign-in (official flow) + offline
- **`src/auth.rs`**. `LaunchMode::Microsoft` added; **offline + Prism kept**. Profile persists only public `microsoft_username`/`microsoft_uuid`; `#[serde(default)]`.
- **Official chain**: Microsoft OAuth2 **device code** (`login.microsoftonline.com/consumers/oauth2/v2.0/devicecode`, scope `XboxLive.signin offline_access`, `authorization_pending`/`slow_down`) → **Xbox Live** (`user.auth.xboxlive.com`, `RpsTicket d=…`, `uhs`) → **XSTS** (`xsts.auth.xboxlive.com`, `RETAIL`, `rp://api.minecraftservices.com/`) → **Minecraft** (`api.minecraftservices.com/authentication/login_with_xbox`, `XBL3.0 x=<uhs>;<xsts>`) → `minecraft/profile` + **entitlements ownership** check. Refresh via `refresh_token`. Online launch args `--uuid`, `--accessToken`, `--userType msa`, `--clientId`, `--xuid`; `offline::online_command`.
- **Tokens in OS keychain only** `keyring` (Windows Credential Manager, macOS Keychain, Linux Secret Service); `keyring::Entry` `Nebula Launcher`/`microsoft`; JSON blob in keychain; **never plaintext file/config/log**; no plaintext fallback. `auth::logout` deletes keychain credential.
- **No embedded secret.** `auth::client_id()` reads `NEBULA_MS_CLIENT_ID` / `option_env!("MS_CLIENT_ID")`. **A Microsoft-approved Azure app id + owned Minecraft license are required; NOT provided/tested here.** Offline unaffected. Browser opened; user code shown.
- `main::sign_in_microsoft` + `auth::refresh` before online launch; Settings `Microsoft account` pill + Sign in/out. `is_configured`. `dashboard` arms.

### Disk space + internet before big downloads + Retry
- **`src/setup/preflight.rs`**: `check_internet` (timeout; clear "No internet access… Retry"; correct Mojang probe `…/mc/game/version_manifest_v2.json`); `check_disk_space` via **`fs4`** (`available_space`; `MIN_FREE_BYTES=1GiB`; clear need/have + Retry); called in `setup::install` before `install_game_files`.
- **Retry**: `SetupPage` stores `last_error` + `retry_action` (`edition`,`source`; `ImportSource: Clone`); `retry()`, `has_retry`, `last_error`; `Event::Started`/`Ready` clear; on `Event::Error` show **"Install failed" + message + Retry** in Play.
- Corrupted-file re-download + hash verify already; downloads cancelled via task; offline/timeout surfaced (Phase 4 friendly dialog hardening pending).

### Tests
- `setup::preflight::tests` disk-space clear message + human sizes; existing 12 + Phase1 paths + friends + installer tests. `preflight` unit.
- `LaunchMode::Microsoft` match arms; `JavaVersion.major`. `cargo fmt`/`clippy` clean.

### Checks (this phase)
- `cargo fmt --check` ✅ · `cargo test --locked` **14 passed, 0 failed, 2 ignored** ✅ · `cargo clippy --locked --all-targets -- -D warnings` ✅ · `cargo build --locked` ✅

### Honest limitations
- **Microsoft auth not executed end-to-end** (no registered Azure app id, no owned Minecraft account, no real Microsoft session, keychain service may be unavailable headless). Full official chain implemented; cannot verify online-server login. `keyring` requires OS keychain; Linux needs Secret Service/dbus. No plaintext fallback.
- **No real Windows build**; `keyring` windows-native + `#[cfg(windows)]` not compiled here; CI `windows-latest` (added) will.
- Disk/internet + Java detection use real FS/network; tested internet probe + disk logic; not on a full Windows volume.
- Can't visually verify Retry UI; no headless click.


## Microsoft sign-in hidden + `microsoft_login` feature flag (off by default)
- `Cargo.toml` `[features] default=[]`; **`microsoft_login = ["dep:keyring"]`**. `keyring` is now **optional**. Default `cargo build/test/clippy` does **not** compile `keyring`, and **`src/auth.rs` real Microsoft code is not active**.
- `src/main.rs`: `#[cfg(feature="microsoft_login")] mod auth;` real official flow; `#[cfg(not(feature="microsoft_login"))] mod auth { ... }` **disabled stub** returns "microsoft_login feature disabled". Code left in place (`src/auth.rs` unchanged).
- **UI hidden when off**: `Microsoft account` mode pill removed; `LaunchMode::Microsoft` settings arm empty; **Sign in with Microsoft** / Sign out only `#[cfg(feature="microsoft_login")]`; `sign_in_microsoft`, `webbrowser_open`, keychain calls only compiled with feature. 
- **Offline profile is default** `LaunchMode::Offline`; **not in first-run**; **not in README setup** (no Microsoft section).
- Verified `cargo clippy --locked --all-targets -- -D warnings` **and** `... --features microsoft_login -- -D warnings`, plus fmt/tests/build, both clean.

## Phase 3 — First-run experience ✅ (implemented; checks green)

### First-run wizard (`src/first_run.rs`)
- Short flow shown until `profile.first_run_complete`: **choose offline username** (`valid_username`, 3–16), **pick RAM**, **pick game directory** (`rfd` folder + field; Nebula keeps own folder; **real Minecraft saves untouched**), **install game** (`SetupPage::show_quick_play`, `setup.poll`, `Retry`, `Event::Ready`), **"You're ready to play"** + Start. **Offline profile default**; `mode=LaunchMode::Offline`. **Microsoft/sign-in not in first-run.**
- `profile.first_run_complete` persisted `#[serde(default)]`. `setup_event`.
- **Friends note**: "Friends connects directly to other players and may use public relay servers. No accounts; no server run by Nebula." + **`friends_enabled`** toggle (**on** by default; `Profile::default`; user can turn off; `poll_friend_events` no-op; no `FriendsService` if off at start).

### Settings
- **Language-ready strings** `src/i18n.rs` `tr(lang,key)`, `profile.language` `en`, English fallback; `first_run` uses keys; `settings.*` keys.
- **RAM** `OfflineProfile.ram_mb` `-Xmx`; **default based on machine** `offline::default_ram_mb()` (`sysinfo::System::total_memory`, ~1/4 clamped 1..8 GiB; 2048 fallback); `profile.offline.ram_mb` + pack `Pack::profile`; slider 512..16384.
- **Java path override** `offline.java` (empty=auto-detect/managed); **game directory** `offline.game_directory`; **Reduce motion** `profile.reduce_motion`; **check for updates** `profile.check_for_updates` (Phase 7 implements action; toggle now); **open logs folder** `paths::logs_dir` + `open_folder`; **reset launcher** `reset_launcher` (default profile, `first_run_complete=false`, keychain logout when `microsoft_login`, child clear).
- Prism/Offline retained; `microsoft_login` hidden.

### Checks
- `cargo fmt --check` ✅ · `cargo test --locked` **15 passed, 0 failed, 2 ignored** ✅ · `cargo clippy --locked --all-targets -- -D warnings` ✅ · `cargo build --locked` ✅ · `--features microsoft_login` clippy ✅.

### Honest limitations
- Not a full i18n translation pack; only keyed `en` + fallback. Can't visually verify first-run UI / no headless click. `check_for_updates` toggle stored; update check is Phase 7. `friends_enabled` gates service start + event polling; runtime toggle doesn't always tear down an already-started `FriendsService`.


## Phase 4 — Reliability ✅ (implemented; checks green)

### Logging + crash reporting (`src/logging.rs`, `tracing`)
- **`tracing` + `tracing-appender` + `tracing-subscriber`**. `init_logging()`: **rotating daily file** `paths::logs_dir()/nebula.YYYY-MM-DD.log`, **7 files retained** (`Rotation::DAILY`, `max_log_files(7)`, `filename_prefix/suffix`, fallback appender), non-blocking `WorkerGuard` held in `main`, no ANSI, no secrets/tokens logged. `tracing::info!/error!`. `mod logging`.
- **Crash handler** `install_crash_handler()` `std::panic::set_hook` (+ chain previous): writes **`crash-<unix>.txt`** in logs folder (version, os-arch, panic message, location, `Backtrace::force_capture`), `tracing::error!`, chains. `main` installs.
- **Open logs folder** Phase 3 `open_folder(logs_dir)`.

### Friendly errors + copy + logs
- `logging::FriendlyError`. `Nebula::error_dialog`. `set_message(_,error=true)` → `tracing::error!` + dialog `title/message/friendly_summary/details/log_path/game_log`. **egui Window `Copy details`** (`ctx.copy_text`), **`Open logs`**, **`Open game log`**, **Close**. `friendly_summary` readable.
- **Game launch problems**: `launch` `Could not start Java` / missing `Minecraft` + `Repair`; `poll_launcher` nonzero **Minecraft crashed/exited** + `latest.log` `game_log_path`, readable; `friendly_summary` `mod` + `Check the game log`; `launch_world`. `setup` missing-Java + `Repair`. `offline::needs_repair`. 
- **`setup_page` last_error + Retry**.

### Offline + timeouts + cancel + corrupted
- **Offline use**: no-Mojang path; `check_internet` clear; install can be retried; game runs installed offline; `worlds` local; `friends` degrade; `setup` `download_files` `from_import`.
- **Timeouts**: `reqwest` `connect_timeout 12s` + `read_timeout 25s`; `preflight::check_internet` `tokio::time::timeout(15s)`; `response_for` retry backoff `should_retry` connect/timeout/5xx/429 (3 attempts); `setup::install` `Retry`.
- **Cancelled downloads**: `SetupPage::cancel` `JoinHandle::abort`, `task.take`, clear + Retry; **Cancel** UI; `tempfile` temp + `persist` no partial; install lock. `setup::install` `fs::create_dir_all`.
- **Corrupted files**: `RemoteFile::verify` SHA-1 + size; `matches_digest`; re-download `NamedTempFile` + `persist`; `setup::install` **Repair** re-verifies; `needs_repair`; `Preflight`. 
- Hash verification + re-download already; not silently ignored.

### Tests added
- `paths::tests` path handling + `exe_name` + `classpath_separator`.
- `offline::launch_tests` launch arg building: `offline_uuid` stable MD5 `OfflinePlayer:` + version bits, **classpath separator both OSes** (`;`/`:` + `env::join_paths`-equiv `join_classpath`), `-Xmx` clamp, `exe_name`. CI runs `windows-latest` + `ubuntu-latest`.
- **installer logic**: existing `setup::tests` (imported save + repair restores, no-partial), `setup::preflight::tests`, `content::pack`, `setup::download`.
- `i18n`. 

### Checks
- `cargo fmt --check` ✅ · `cargo test --locked` **20 passed, 0 failed, 2 ignored** ✅ · `cargo clippy --locked --all-targets -- -D warnings` ✅ · `cargo build --locked` ✅ (`--features microsoft_login` clippy ✅).

### Honest limitations
- Can't trigger a real crash/panic + can't visually verify dialog; "Copy details"/"Open logs" not clicked; can't test actual game crash reading `latest.log`. Rotation + 7 retained logically; not inspected on disk. Windows `notepad` open; `xdg-open`. 
- Cancelled download mid-stream not stress-tested; no-partial via temp. 
- No test on every corrupted-file scenario; existing hash/repair tests. CI `windows-latest` + `ubuntu-latest` runs both-OS test, not run here.


## Phase 5 — Packaging ✅ (implemented; Linux artifacts built + verified; Windows configured)

### cargo-packager
- **cargo-packager 0.11.8** CLI + **`[package.metadata.packager]`** in Cargo.toml. `product-name`, `identifier com.nebula.launcher`, `category Game`, `copyright disclaimer`, `icons`, `resources`, `linux.generate-desktop-entry`, `deb`, `appimage`, `windows`, `nsis.installer-mode`. `package.sh` + `package.ps1`. **Version from Cargo.toml only.**
- `cargo build --release --locked` then `cargo packager -f deb -f appimage -r`. 

### Windows installer
- **`cargo packager -f nsis -r`** (or `wix` `.msi`). `windows_subsystem="windows"` release no console. NSIS **Start menu + desktop shortcuts + uninstaller** + app icon. `package.ps1`. **`Nebula-Setup-<version>-x64.exe`.** Windows artifact built on Windows/CI (not on this Linux host). Existing `build-windows.ps1` `.exe`/`.zip` retained.

### Linux `.deb` + AppImage
- `.deb` `deb section games`, `Name=Nebula Launcher`, `Icon=nebula-launcher`, `Categories=Game;`. AppImage `linuxdeploy` + `appimagetool`, AppRun permissions + `--no-check-permissions` fallback. **`Nebula-<version>-x86_64.AppImage`**, **`Nebula-<version>-x86_64.deb`.** `.rpm`/Flatpak optional not built.

### App icon (no Mojang/Microsoft art)
- **one vector source `assets/app-icon.svg`.** `.ico` `assets/app-icon.ico`; PNG `assets/icons/app-icon-{16,32,48,64,128,256,512,1024}.png`; `assets/app-icon.png`. embedded `include_bytes!` + packager icons; custom Nebula. 

### Outputs (this machine, v0.1.0, release; `dist/`)
- `dist/Nebula-0.1.0-x86_64.AppImage` — **14,719,480 bytes (~15M)**
- `dist/Nebula-0.1.0-x86_64.deb` — **15,096,954 bytes (~15M)**
- Windows `Nebula-Setup-0.1.0-x64.exe` — **not built here** (no NSIS/Windows toolchain; Phase 6 CI).
- `.cargo-packager` work dir inside `dist`; not artifact.

### Verification
- `cargo fmt --check` ✅ · `cargo test --locked` 20+2 ✅ · `cargo clippy --locked --all-targets -- -D warnings` ✅ · `cargo build --locked` + `cargo build --release --locked` ✅.
- **AppImage install + launch on this machine, clean data folder**: `XDG_DATA_HOME=/tmp/opencode/qa-appimage HOME=... XDG_CONFIG_HOME=... ./dist/Nebula-0.1.0-x86_64.AppImage --appimage-extract-and-run`, `DISPLAY=:99` Xvfb; launched no panic; screenshot saved; created `XDG_DATA_HOME/.cache`. 
- **`.deb` install + launch**: no `dpkg`/`apt` on this Arch host; extracted `.deb` (`ar x`, `data.tar.gz`+`control.tar.gz`), verified `usr/bin/nebula-launcher`, `nebula-launcher.desktop`, icons, ran `/usr/bin/nebula-launcher` from extracted tree with clean `XDG_DATA_HOME`; no panic; screenshot. (Ubuntu `dpkg -i` path documented; `windows-latest`/`ubuntu-latest` CI.)
- **AppImage `appimagetool`** needed `chmod -R a+rX` + `a+x AppRun` (package.sh handles).
- Can't run a real Windows installer here; can't visually inspect; no `dpkg` on this machine.

### README
- `## Build installers / packages` exact `cargo install cargo-packager`, `cargo build --release --locked`, `cargo packager -f deb/appimage/nsis -r`, `sh package.sh`, `package.ps1`, artifact names, `.deb` `dpkg`, AppImage run, clean `XDG_DATA_HOME`, **Mojang/Microsoft disclaimer**.


## Phase 6 — Build & release automation ✅
- **`.github/workflows/release.yml`** triggers **`push.tags: v[0-9]+.[0-9]+.[0-9]+`** (e.g. **v0.1.0**); `permissions: contents: write`. 
- **`test` first** on **windows-latest + ubuntu-latest**: `cargo fmt --check`, `clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, `cargo build --locked --release`; `needs: test`. `Swatinem/rust-cache@v2`. 
- **`build-windows` (windows-latest)**: `cargo-packager` **NSIS** `cargo packager -f nsis -r`, `x86_64-pc-windows-msvc`, renamed **`Nebula-Setup-<version>-x64.exe`**. 
- **`build-linux` (ubuntu-latest)**: `cargo packager -f deb -r`, `-f appimage -r`, renamed **`Nebula-<version>-x86_64.deb`** + **`Nebula-<version>-x86_64.AppImage`** (+ appimagetool fallback). 
- **SHA-256**: `sha256sum` / `Get-FileHash -Algorithm SHA256`, `SHA256SUMS-*.txt`, **`SHA256SUMS.txt`**. 
- **`publish`**: `actions/download-artifact`, `softprops/action-gh-release@v2`, `tag_name`, `generate_release_notes`, `fail_on_unmatched_files`, files + checksums. 
- Existing `ci.yml` (Phase1.5 push/PR windows+ubuntu) + `windows-build.yml` unchanged.
- **README**: `## Create a release`, exact `git add -A`, `git commit`, **`git tag -a v0.1.0 -m ...`**, **`git push origin main`**, **`git push origin v0.1.0`**; download + test **`Nebula-Setup-0.1.0-x64.exe`** from Release Assets, **`SHA256SUMS.txt`** verify, `Get-FileHash`/`certutil`, SmartScreen `More info→Run anyway`, `currentUser`, shortcuts + uninstaller, first run, clean `%APPDATA%\nebulalauncher`, **two internet connections** for Friends, disclaimer.
- Checks `cargo fmt --check`, `clippy`, `test`, `build` green locally. 

### Honest limitations
- **GitHub Actions not run** (no GitHub repo pushed; no token; this Arch host no `dpkg`/NSIS). `windows-latest`/`ubuntu-latest` CI defined, not executed. Real `.exe` + release publishing require pushing tag on GitHub. **No signing**; SmartScreen. 


## Phase 7 — Updates ✅ (implemented; checks green; real update not fetched)

### `src/update.rs`
- **On start** (and **Settings → Check for updates**) if `profile.check_for_updates` (Phase3, default true): `update::check_for_updates`. 
- **GitHub Releases `latest`**: `https://api.github.com/repos/<repo>/releases/latest`, `Accept application/vnd.github+json`, `User-Agent`. `repo()` `CARGO_PKG_REPOSITORY` (`Cargo.toml repository https://github.com/Dopethedev/nebula-launcher`) + `NEBULA_REPOSITORY`; normalize. `tag_name`, `body`, `html_url`, `assets`. 
- **Newer version**: `version_newer` semver-ish `v0.1.0`, `0.1.1`, `0.1.0.1`. `CURRENT_VERSION=CARGO_PKG_VERSION`. 
- **"Update available" banner** (`egui::Panel::top`): tag + release notes + **Download** (one-click) + **View release** + **Dismiss**; **never update silently**; offline/timeout/no-asset **non-fatal**. `update_available`, `update_checked`. 
- **One-click download + verify SHA-256 before installing**: `download_and_verify`. Fetches `SHA256SUMS.txt` (`CHECKSUMS_ASSET`); `expected_sha256` `sha256sum` format; `sha2::Sha256` + `hex`; **checksum mismatch / missing checksum → not install**; `setup::write_atomic`; saves `cache/updates`; `open_folder`; **tells user**; no auto-install. 
- **OS asset**: Windows `Nebula-Setup-*-x64.exe`, Linux `.AppImage`/`.deb`, macOS dmg. 
- **`microsoft_login`.** `webbrowser_open` no longer gated. 
- **`check_for_updates` Settings**. 

### Tests
- `version_newer`, `repo_normalizes`, `expected_sha256_parses_sums`. `fmt`/`clippy`/`test` + `microsoft_login`. 

### Checks
- `cargo fmt --check` ✅ · `cargo test --locked` **23 passed, 0 failed, 2 ignored** ✅ · `cargo clippy --locked --all-targets -- -D warnings` ✅ · `cargo build --locked` ✅ · `--features microsoft_login` clippy ✅. 

### Honest limitations
- **Not fetched a real newer GitHub Release**; current `v0.1.0` not newer. Can't verify a real downloaded update + checksum install on Windows; can't click. Requires published release with matching asset + `SHA256SUMS.txt`. **No silent update**; one-click download then user installs. 


## Phase 8 — Final quality pass ✅ (repo checks green; manual real-machine QA listed)

### `QA_CHECKLIST.md`
- Clean install, first run, vanilla, Fabric mods, modpacks, worlds/friends, uninstall; **Windows 10/11 + Ubuntu**; clean data; **real saves untouched**; SHA-256; `microsoft_login`; updates; `tracing`; **Friends two internet connections**; `nebula1`; `world_name`; `microsoft_login`; `dpkg`/AppImage; `windows-latest`+`ubuntu-latest`; pixel; honest not-verified.

### `README.md`
- screenshots `docs/screenshots/{play,friends,mods,worlds,settings}.png` (Xvfb; not pixel-verified); **Download** Releases; **Windows + Ubuntu install**; **`cargo fmt/clippy/test/build`, `cargo-packager`**; **troubleshooting**; **LICENSE** `THIRD_PARTY_LICENSES` `QA_CHECKLIST`. 

### `LICENSE` + `THIRD_PARTY_LICENSES`
- **MIT** `Cargo.toml license`. `cargo-about` **0.9.3** `about.toml` + `about.hbs` `--output-file`. **`THIRD_PARTY_LICENSES`** + embedded fonts `UFL/OFL/MIT`. 

### Disclaimer
- **Nebula is not an official Minecraft product and is not approved by or associated with Mojang or Microsoft.** no Mojang logos/assets; Minecraft Mojang-only not bundled. `LICENSE`, `THIRD_PARTY`, README, `packager.copyright`, `QA`, `WINDOWS`. 

### Checks
- `cargo fmt --check` ✅ · `cargo test --locked` **23 passed, 0 failed, 2 ignored** ✅ · `cargo clippy --locked --all-targets -- -D warnings` ✅ · `cargo build --locked` + `cargo build --release --locked` ✅ · `cargo packager` · `microsoft_login`. 

### Honest limitations
- **No real Windows GUI test**, no real `dpkg`/NSIS/SmartScreen, no real update, no real `microsoft_login`, no real two-GUI/cross-internet Friends; can't pixel-verify. Screenshots headless not inspected. `cargo-about` generated; not `cargo-deny`. CI not run. `world_name`. `Cargo.lock`. 
