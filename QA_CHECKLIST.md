# Nebula Launcher — QA Checklist (Phase 8)

Record the version from `Cargo.toml` and the release or source revision under test. Run on **Windows 10, Windows 11, and Linux** and record each result with notes.

**Disclaimer:** Nebula is not an official Minecraft product and is not approved by or associated with Mojang or Microsoft. No Mojang/Microsoft logos or assets. Minecraft game files are downloaded at runtime from Mojang only, never bundled.

## Preconditions
- Fresh OS user / clean profile.
- Clean data folder: Windows `%APPDATA%\nebulalauncher`, `%LOCALAPPDATA%\nebulalauncher`, `%APPDATA%\nebulalauncher\minecraft`, `\friends`, `\logs`, config; Linux `$XDG_DATA_HOME/nebulalauncher`, `$XDG_CONFIG_HOME/nebulalauncher`, `$XDG_CACHE_HOME/nebulalauncher` (`~/.local/share`, `~/.config`, `~/.cache` defaults). For isolated tests `XDG_DATA_HOME=$(mktemp -d) XDG_CONFIG_HOME=$(mktemp -d)`. 
- No real Minecraft saves in the test profile; later verify `~/.minecraft/saves` / `%APPDATA%\.minecraft\saves` **untouched**.
- Internet for install + downloads; **two internet connections for real Friends cross-network test**; offline mode test separate.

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

## F. Account-free private worlds

Use disposable profiles and a daylight test world. On Linux, two instances on
one machine need distinct `XDG_DATA_HOME`, `XDG_CONFIG_HOME` and
`XDG_CACHE_HOME` directories. For the cross-network test, use two players on
separate internet connections, such as home broadband and a mobile hotspot.

1. Use distinct offline usernames. Install Minecraft Java 1.21.1 with
   **Fabric · World hosting** and Nebula Companion on the host and **Vanilla**
   on the guest. Leave Microsoft sign-in off.
2. Open the host's single-player world. Select **Esc → Open to LAN → Start LAN
   World**. In Nebula, open **Worlds** and click **Host world** after it detects
   the world. Keep both host apps open.
3. On the host, add the guest's exact Minecraft username under **Friends →
   Saved world addresses**. Select the guest on **Worlds**, click **Copy
   invite**, and send the `nebula1:` code. On the guest, close any running
   Minecraft, paste the code on **Worlds**, and click **Join world**.
4. Each player walks while the other watches. Send a distinct in-game chat
   message from each side and confirm it arrives on the other client. On the
   guest's Nebula **Worlds** page, record **Direct** or **Relayed** and the
   latency while Minecraft is connected.
5. Click **Revoke invite** on the host. The active guest can continue to play.
   On the guest, quit Minecraft and click **Disconnect** in Nebula if the
   session is still shown. Retry the same code with **Join world**. Verify
   Nebula rejects it before launching Minecraft and the host sees no new join.
6. Copy a fresh invite and verify the guest can rejoin. Click **Stop sharing**
   on the host. Verify the guest game disconnects, the host world stays open,
   and its launcher returns to **Host world**.

| Environment | Result | Route |
| --- | --- | --- |
| Published Linux v0.1.3 AppImage, Arch Linux, two isolated instances on one machine, 2026-12-04 | Passed with preinstalled disposable game files. Both clients saw the other avatar move and received chat. A revoked code gave the generic `connection lost` error and launched no game. A fresh code worked. Stop sharing disconnected the guest, and the host world stayed open. | Direct · 0 ms |
| Patched source build based on `db78305`, same Linux setup, 2026-12-04 | Reran the complete sharing flow. Both clients saw movement and received chat. Revocation left the active guest connected and blocked a fresh join before Minecraft launched. Nebula reported that the invite was no longer valid or the host world was closed and asked the guest to get a new code. A new code worked. Stop sharing disconnected the guest and left the host world open. | Direct · 1 ms |
| Two independent internet connections | Open. The QA machine had a single uplink and no independent peer was available. | Unobserved |
| Public relay gameplay | Open. | Unobserved |
| Windows 10 / 11 manual gameplay | Open. The v0.1.3 Windows CI and NSIS build passed. | Unobserved |

The earlier v0.1.3 Linux test also recorded a clean AppImage installation and
reopening a single-player save offline. See the [v0.1.3
release](https://github.com/Dopethedev/nebula-launcher/releases/tag/v0.1.3)
and [release workflow](https://github.com/Dopethedev/nebula-launcher/actions/runs/47296540438).

## G. Friends (serverless)
- [ ] **Friends tab**; **Copy friend ID**; `nebula-friend1:`; `nebula-friends/1`; persistent Iroh `SecretKey` `0600`/Windows; `friends.json`; `chats/<peer>.json`; add; `Request/Accept`; `Presence::Online/InGame/Offline`; **≤5**; **Chat**; per-friend chat; unread; `Typing`; `format_time`; toasts; **Invite to my world**; `WorldInvite`; MC username. **`friends_enabled`** note + off. 
- [ ] Run Friends requests, presence, launcher chat, and **Invite to my world** between two GUI instances on separate internet connections. Automated coverage exists in `two_instances_add_friend_chat_and_world_invite`. Section F records gameplay and code sharing through **Saved world addresses**.
- [ ] No `microsoft_login` requirement; offline. 

## H. Updates (Phase 7)
- [ ] `check_for_updates`; GitHub Releases `latest`; `vX.Y.Z`; **Update available** + notes + Download; **SHA-256 verify `SHA256SUMS.txt`; no silent install**; offline non-fatal; `microsoft_login` unaffected. 

## I. Uninstall + reset
- [ ] Windows NSIS uninstaller / `apt remove` / AppImage delete. **Reset launcher**. Delete data folder → fresh first-run. No secrets in data; keychain only (`microsoft_login`); no plaintext tokens. Real saves `.minecraft` not removed. `logs`. 

## J. Windows 10/11 + Ubuntu manual checklist (cannot verify here)
- [ ] Real Windows 10 + 11; real GPU; **HiDPI 100/125/150/200%**; fonts; `windows_subsystem` no console; `keyring` if `microsoft_login`; `%APPDATA%`; NSIS; SmartScreen. 
- [ ] Real Ubuntu; X11 + Wayland; `xdg-open`, `dpkg`, AppImage FUSE; `tracing`; `open_folder`. 
- [ ] Real `microsoft_login` `microsoft_login=["dep:keyring"]` + Azure + owned MC + two internet. 
- [x] v0.1.3 release CI passed on `windows-latest` and `ubuntu-latest` and published the packages.
- [ ] Pixel layout; can't image-input. 

## Honest notes
- Earlier QA covered `fmt`, `test`, `clippy`, debug and release builds, Linux AppImage launch, and launch from an extracted `.deb`. Windows GUI, update installation, Microsoft sign-in, and installation via `dpkg` still need manual verification.
- `NEBULA_PAGE`, `nebula1`, `microsoft_login`, `XDG`, `%APPDATA%`. 
