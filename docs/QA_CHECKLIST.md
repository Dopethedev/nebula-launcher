# Nebula Launcher — QA Checklist

Current candidate version from `Cargo.toml` (`0.1.20`). Run on **Windows 10, Windows 11, and Linux** and record each result with notes. "Cannot verify here" = needs manual test on a real machine. **Fix everything verifiable**; honest limits below.

> Sections A–J retain the baseline checklist and `v0.1.4-rc.1` verification record; Section K covers features and security hardening added in `v0.1.5–v0.1.15`.

**Disclaimer:** Nebula is not an official Minecraft product and is not approved by or associated with Mojang or Microsoft. No Mojang/Microsoft logos or assets. Minecraft game files are downloaded at runtime from Mojang only, never bundled.

## Preconditions
- Fresh OS user / clean profile.
- Clean data folder: Windows `%APPDATA%\nebulalauncher`, `%LOCALAPPDATA%\nebulalauncher`, `%APPDATA%\nebulalauncher\minecraft`, `\friends`, `\logs`, config; Linux `$XDG_DATA_HOME/nebulalauncher`, `$XDG_CONFIG_HOME/nebulalauncher`, `$XDG_CACHE_HOME/nebulalauncher` (`~/.local/share`, `~/.config`, `~/.cache` defaults). For isolated tests `XDG_DATA_HOME=$(mktemp -d) XDG_CONFIG_HOME=$(mktemp -d)`. 
- No real Minecraft saves in the test profile; later verify `~/.minecraft/saves` / `%APPDATA%\.minecraft\saves` **untouched**.
- Internet for install + downloads; **two internet connections for real Friends cross-network test**; offline mode test separate.

## v0.1.4-rc.1 verification

- [x] Formatting, Clippy, full tests, and release builds passed in Ubuntu and Windows CI. The local Linux suite passed 34 tests. All three live Modrinth tests passed in separate runs, covering setup sharing, ordinary mod install, and isolated modpack install.
- [x] Two disposable Fabric profiles. Export Iris 1.8.7, import Iris and required Sodium 0.6.9 over Sodium 0.6.1, and check the local-JAR notice. Verify that preview leaves the destination untouched.
- [x] Force a SHA-512 failure on Iris after Sodium is prepared. Compare the recipient's original mods, index, and save byte for byte. Run the partial-preparation and commit-rollback regression tests.
- [x] Restore after a successful Apply and compare the recipient's original files. Verify the sender's files stayed untouched.
- [x] Linux x86_64 AppImage built. On Xvfb, `--appimage-extract-and-run` opened the clean welcome screen and the sharing screen with isolated profiles. Native FUSE launch was blocked by the host mount policy.
- [x] Windows x64 NSIS installer built in CI. Verified the CI SHA-256 checksum, installer archive integrity, and x64 launcher payload. [Installer build](https://github.com/Dopethedev/nebula-launcher/actions/runs/47473394790)
- [ ] Real Windows 10/11 installer run and launcher smoke test, native Ubuntu/Wayland, and cross-network Friends relay. Publishing is a separate step.

## A. Clean install
- [ ] **Windows 10** + **Windows 11**: download `Nebula-Setup-<v>-x64.exe`, verify `SHA256SUMS.txt`, run. SmartScreen unknown-publisher → "More info→Run anyway" (not signed). `currentUser` no admin. Start menu + desktop shortcuts; app icon. Uninstall available. **Ubuntu**: `.deb` `sudo dpkg -i Nebula-<v>-x86_64.deb`; or AppImage `chmod +x` + run (`--appimage-extract-and-run`). 
- [ ] App launches; **single instance** second launch shows "Nebula is already running"; no console on Windows release.
- [ ] `LICENSE`, `THIRD_PARTY_LICENSES`, disclaimer present; logs folder exists; rotating `tracing`.
- [ ] `cargo fmt --check`, `cargo test --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo build --locked`, `cargo build --release --locked`, `cargo packager`. 

## B. First run (Phase 3)
- [ ] Welcome shown; **offline default**; **choose username** (3–16); **no Microsoft** (unless `microsoft_login`); pick **RAM** (default machine); pick **game directory**; **install Minecraft 1.21.1**; **disk + internet preflight**; **Java 21 auto** (no user Java); progress; **Retry/Cancel**; "You're ready to play". 
- [ ] Real saves untouched. `microsoft_login` hidden default. Friends note + can turn off.

## C. Vanilla (offline)
- [ ] Install Vanilla 1.21.1; `Play Minecraft ▶`; offline username exact; launch. `isolated profile`; repair re-verifies SHA-1; import no overwrite. 

## D. Fabric mods
- [ ] Fabric install; **Nebula Companion** `.jar`; add local `.jar`; **Modrinth** mod + **required deps**; **`fabric-loader` exact**; `.nebula-lan-port`; mods in isolated profile; no partial install; real mod launch. (real network tests `#[ignore]`.) `microsoft_login` off. 

## E. Modpacks
- [ ] `.mrpack` local + **Modrinth modpack**; required deps; **per-pack saves/mods/settings**; `Pack::profile`; `game-files`; `active_pack`; **Installed→Select for Play→Play after restart**; **switch back Vanilla**; no partial. Real `install_pack` + isolated tested; **real GUI selected-pack launch + restart + switch-back + Friends-after-pack not run**. CurseForge/other loaders excluded. 

## F. Worlds / private worlds
- [ ] Open single-player → LAN; **Fabric/Quilt + Companion** (or game-log LAN detection); host; `.nebula-lan-port`; `setOnlineMode(false)`; `nebula1:` invite; **`name=mc_username` exact**; `worlds::revoke`/`stop_sharing`; Stop. **two-instance local E2E**; `companion/dist/nebula-companion-0.1.0.jar`. Real `world_name` is passed in friend invites (see quick-actions check below). 
- [ ] `worlds` saved worlds; real saves untouched. `nebula1` username caveat. 
- [ ] **Quick actions:** **Share World** + **Join Invite** on **Play** and **Friends**; world name + invited username + connection status (`Direct`/`Relayed`/`Disconnected`); recovery hints for **username mismatch**, **revoked invite**, **host stopped sharing**; pasted `nebula1:` code path; friend **WorldInvite** path.
- [ ] **Installed library** (Play): card per setup w/ artwork, MC version, loader, **Play**, **favorite**, **per-setup RAM** (GB, 0.5 step, min 2, ~75% max, stored MB, recommended 4 GB, applied at launch incl. packs), **Saves** + **Logs**; isolation intact.
- [ ] **Modrinth details** in-app: screenshots, description, compatible 1.21.1 versions, required dependencies.
- [x] **Share setup GUI:** Verified the selected Fabric name and game directory, exact versions and local JAR notice, Cancel without a backup, Apply, and Restore. Verified that selecting a Vanilla pack hides sharing instead of targeting the main installation.
- [x] During an AppImage Apply with an earlier backup present, Import and Restore were disabled. Clicking them opened no picker and kept the previous backup intact during preparation.
- [x] The corrected AppImage applied the import to the selected Fabric modpack only, preserving the main profile’s mods and save. **Play modpack** was disabled during preparation.
- [ ] Exercise the remaining launch shortcuts during Apply on installed Minecraft profiles.
- [ ] Disposable profiles + copies of saves; verify join, movement, chat, invite revocation, **Stop sharing**, setup sharing; record **Direct/Relayed** when observed.

| Environment | Result | Route |
| --- | --- | --- |
| Published Linux v0.1.3 AppImage, Arch Linux, two isolated instances on one machine, 2026-12-04 | Passed with preinstalled disposable game files. Both clients saw the other avatar move and received chat. A revoked code gave the generic `connection lost` error and launched no game. A fresh code worked. Stop sharing disconnected the guest, and the host world stayed open. | Direct · 0 ms |
| Patched source build based on `db78305`, same Linux setup, 2026-12-04 | Reran the complete sharing flow. Both clients saw movement and received chat. Revocation left the active guest connected and blocked a fresh join before Minecraft launched. Nebula reported that the invite was no longer valid or the host world was closed and asked the guest to get a new code. A new code worked. Stop sharing disconnected the guest and left the host world open. | Direct · 1 ms |
| Two independent internet connections | Open. The QA machine had a single uplink and no independent peer was available. | Unobserved |
| Public relay gameplay | Open. | Unobserved |
| Windows 10 / 11 manual gameplay | Open. The v0.1.3 Windows CI and NSIS build passed. | Unobserved |

## G. Friends (serverless)
- [ ] **Friends tab**; **Copy friend ID**; `nebula-friend1:`; `nebula-friends/1`; persistent Iroh `SecretKey` `0600`/Windows; `friends.json`; `chats/<peer>.json`; add; `Request/Accept`; `Presence::Online/InGame/Offline`; **≤5**; **Chat**; per-friend chat; unread; `Typing`; `format_time`; toasts; **Invite to my world**; `WorldInvite`; MC username. **`friends_enabled`** note + off. 
- [ ] Run Friends requests, presence, launcher chat, and **Invite to my world** between two GUI instances on separate internet connections. Automated coverage exists in `two_instances_add_friend_chat_and_world_invite`. Section F records gameplay and code sharing through **Saved world addresses**.
- [ ] No `microsoft_login` requirement; offline. 

## H. Updates (Phase 7 + signing)
- [ ] `check_for_updates`; GitHub Releases `latest`; `vX.Y.Z`; **Update available** + notes + Download + **Launch update**; **HTTPS GitHub-only URL/redirect enforcement**, anti-downgrade check, **SHA-256 verify `SHA256SUMS.txt`**, and **Ed25519 signature verify `SHA256SUMS.txt.sig`** (embedded official public key / `NEBULA_UPDATE_PUBKEY`); **no silent install**; offline non-fatal; `microsoft_login` unaffected. 

## I. Uninstall + reset
- [ ] Windows NSIS uninstaller / `apt remove` / AppImage delete. **Reset launcher**. Delete data folder → fresh first-run. No secrets in data; keychain only (`microsoft_login`); no plaintext tokens. Real saves `.minecraft` not removed. `logs`. 

## J. Windows 10/11 + Ubuntu manual checklist (cannot verify here)
- [ ] Real Windows 10 + 11; real GPU; **HiDPI 100/125/150/200%**; fonts; `windows_subsystem` no console; `keyring` if `microsoft_login`; `%APPDATA%`; NSIS; SmartScreen. 
- [ ] Real Ubuntu; X11 + Wayland; `xdg-open`, `dpkg`, AppImage FUSE; `tracing`; `open_folder`. 
- [ ] Real `microsoft_login` `microsoft_login=["dep:keyring"]` + Azure + owned MC + two internet. 
- [x] v0.1.3 release CI passed on `windows-latest` and `ubuntu-latest` and published the packages.
- [ ] Pixel layout; can't image-input. 

## K. Features & Security Hardening (`v0.1.5–v0.1.15`)
- [ ] **Asset root & launch args (`v0.1.5`):** `${assets_root}` resolves properly; Minecraft 1.21.1 loads sounds, music, and icons (`17.json`).
- [ ] **Invites tab & notifications (`v0.1.6`):** dedicated Invites tab, sidebar live-invite badge, Play-rail Invite box, 12s clickable toast, revoked/offline invite pruning (`WorldInviteRevoked`).
- [ ] **Custom offline skins & profile switcher (`v0.1.7–v0.1.8`):** local loopback `SkinServer` + `nebula-skin-agent.jar` renders `64×64`/`64×32` Classic/Slim skins; P2P friend skin sync (`FriendMsg::ProfileSkin`); header/sidebar profile switcher updates skin server & broadcasts to friends; DNS-rebinding/CSRF protection (`Host`/`Origin`/`Referer` checks + ephemeral URL token).
- [ ] **All-version / all-loader `.mrpack`, mod management & LAN auto-host (`v0.1.7`, `v0.1.9`, `v0.1.11`):** **All Minecraft versions** toggle installs Vanilla/Fabric/Quilt/Forge/NeoForge `.mrpack` packs; enable/disable (`.disabled`), remove, check/apply updates; `.mrpack` export; 1-click `.mrpack` updater preserving saves/logs/settings; Quilt `1.21.1` companion support; game-log `"Local game hosted on port ..."` detection & Auto-host.
- [ ] **Host controls & P2P auto-sync (`v0.1.9–v0.1.12`):** live guest list (route/RTT/duration), **Kick**, **Lock/Unlock world**, **Install & Join** / **Sync & Join** auto-syncing host mods; explicit confirmation prompt before downloading unverified custom local `.jar` mods over Iroh; rate limiting & stream/connection caps.
- [ ] **In-game Social Overlay & IPC auth (`v0.1.11`, `v0.1.14`):** `F8`, Pause & Title Screen **Nebula Social** panel and HUD notifications in Fabric/Quilt `1.21.1`; fresh 256-bit `NEBULA_OVERLAY_TOKEN` passed via child env var; `.nebula-overlay` symlink rejection & constant-time token verification.
- [ ] **Data packs, mod cache, backups, `mclo.gs`, wrappers (`v0.1.11`):** per-world data packs manager; SHA-512 hardlink `mod-cache` + space-saved stats + **Clear cache**; zip world save backup/atomic restore/delete with zip-slip & symlink guards; `mclo.gs` upload with token redaction; per-instance/global wrapper command (e.g., `gamemoderun`, `mangohud`).
- [ ] **Cosmic opening animation (`v0.1.15`):** 2.25s splash plays while `FriendsService::start` runs off the UI thread; click/`Space`/`Enter`/`Esc` skip; `reduce_motion` auto-skip; **Show opening animation on startup** & **Replay intro** under **Settings → Appearance**.
- [ ] **Supply-chain & CI gates (`v0.1.13–v0.1.14`):** `cargo deny check`, byte-for-byte reproducible rebuild verification for `nebula-skin-agent.jar` and `nebula-companion-0.1.0.jar`, Sigstore build provenance attestations, and optional Authenticode signing hook (`WINDOWS_CERT_PFX` / `WINDOWS_CERT_PASSWORD`).

## Honest notes
- Earlier QA covered `fmt`, `test`, `clippy`, debug and release builds, Linux AppImage launch, and launch from an extracted `.deb`. Windows GUI, update installation, Microsoft sign-in, and installation via `dpkg` still need manual verification.
- `NEBULA_PAGE`, `nebula1`, `microsoft_login`, `XDG`, `%APPDATA%`. 
