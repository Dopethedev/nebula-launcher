# Building and packaging Nebula

## Run and check locally

Install Rust with the stable toolchain and add `rustfmt` and `clippy`. On Windows, use Rust MSVC and the Visual Studio Build Tools. Set the `microsoft_login` Cargo feature if you need to build the optional sign-in integration.

```sh
rustup component add rustfmt clippy
cargo run --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny check
```

CI runs `cargo deny check` (using `deny.toml` for RustSec advisories, licenses, bans, and sources) alongside reproducible rebuild checks for both bundled Java JARs.

The launcher bundles two prebuilt Java artifacts:
- `companion/dist/nebula-companion-0.1.0.jar` — Fabric/Quilt `1.21.1` companion mod (LAN hosting + `F8` in-game social overlay).
- `skin-agent/dist/nebula-skin-agent.jar` — lightweight Java agent for custom offline skins.

After modifying either Java project, rebuild it deterministically with Java 21 (and `TZ=UTC` so CI byte-for-byte verification passes) before committing or building the launcher:

```sh
# Fabric/Quilt companion
cd companion
TZ=UTC ./gradlew build --no-daemon
cp build/libs/nebula-companion-0.1.0.jar dist/

# Skin agent (from repo root)
TZ=UTC ./skin-agent/build.sh
```

## Package a release build

Install `cargo-packager` with `cargo install cargo-packager --locked`. Packaging reads the version from `Cargo.toml` and writes artifacts to `dist/`. The launcher icon comes from `assets/app-icon.svg`.

| Platform | Command | Packages |
| --- | --- | --- |
| Linux | `sh scripts/package.sh` | x86-64 `.deb` and AppImage |
| Windows | `powershell -ExecutionPolicy Bypass -File scripts/package.ps1` | x64 NSIS `.exe` installer |

Run `cargo build --release --locked` before invoking `cargo packager` directly. Select `-f deb` or `-f appimage` on Linux, or `-f nsis` on Windows. Add `-r -o dist` to package the release binary. Windows packaging requires NSIS, while WiX can build an optional MSI. See [Windows build notes](WINDOWS.md) for toolchain setup.

For a clean Linux package smoke test, set `XDG_DATA_HOME` and `XDG_CONFIG_HOME` to new temporary directories. The default Linux game directory is `$XDG_DATA_HOME/nebulalauncher/minecraft`, with `~/.local/share` used when `XDG_DATA_HOME` is unset. See the [QA checklist](QA_CHECKLIST.md) for desktop and multiplayer testing.

## Publish a release

The [release workflow](../.github/workflows/release.yml) builds and publishes a GitHub Release when a matching `vX.Y.Z` tag is pushed. Match the tag to `Cargo.toml` and review the changelog and QA checklist before pushing it. The workflow:

1. Runs `fmt`, `clippy`, `test`, and release builds on Ubuntu and Windows.
2. Runs `cargo deny check` and byte-for-byte reproducible rebuild checks for `nebula-skin-agent.jar` and `nebula-companion-0.1.0.jar`.
3. Packages Linux (`.deb`, `.AppImage`) and Windows (NSIS `.exe`) installers, generates SHA-256 checksums, and attaches Sigstore build provenance attestations (`actions/attest-build-provenance@v2`).
4. Optionally signs the Windows installer with Authenticode `signtool` when `WINDOWS_CERT_PFX` and `WINDOWS_CERT_PASSWORD` repository secrets are configured.
5. Combines `SHA256SUMS.txt`, signs it with Ed25519 via OpenSSL when `NEBULA_UPDATE_SIGNING_KEY` is configured (verified against the embedded official public key in `src/update.rs` or `NEBULA_UPDATE_PUBKEY`), and publishes the installers, `SHA256SUMS.txt`, and `SHA256SUMS.txt.sig` to the GitHub Release.

The [website source](../website/index.html) uses versioned links for the public download packages. After a new stable release, update the version label and download links together (including the checksum link and Linux installation commands) and push to `main`. The [pages workflow](../.github/workflows/pages.yml) automatically deploys `website/` to the `gh-pages` branch.
