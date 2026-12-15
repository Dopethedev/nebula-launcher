# Building and packaging Nebula

## Run and check locally

Install Rust with the stable toolchain and add `rustfmt` and `clippy`. On Windows, use Rust MSVC and the Visual Studio Build Tools. Set the `microsoft_login` Cargo feature if you need to build the optional sign-in integration.

```sh
rustup component add rustfmt clippy
cargo run --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The launcher includes a built copy of the Fabric companion. After changing the companion, use Java 21 to rebuild it and update the bundled artifact before building the launcher.

```sh
cd companion
./gradlew build
cp build/libs/nebula-companion-0.1.0.jar dist/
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

The [release workflow](../.github/workflows/release.yml) builds and publishes a GitHub Release when a matching version tag is pushed. Match the tag to `Cargo.toml` and review the changelog and QA checklist before pushing it. The workflow checks Ubuntu and Windows, packages both platforms, and attaches the installers and `SHA256SUMS.txt` to the release.

The [website source](../website/index.html) uses versioned links for the public download packages. After a new stable release, update the version label and download links together, including the checksum link and the Linux installation commands. GitHub Pages serves the root of `gh-pages`, so website updates need to land there as well.
