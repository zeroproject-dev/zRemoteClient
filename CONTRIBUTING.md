# Contributing to zRemoteClient

Issues and pull requests are welcome in English or Spanish. For a security concern, follow [SECURITY.md](SECURITY.md) before sharing details.

## Build requirements

Use a recent stable [Rust toolchain](https://rustup.rs/) with Cargo and rustfmt. The workspace uses Rust 2024 and has been built with Rust 1.99.1. Run commands from the repository root. Keep `Cargo.lock` in version control.

The default build includes IronRDP. It needs a native compiler toolchain for dependencies, including AWS-LC. Running the desktop client requires a graphical session with a wgpu-compatible driver.

| Platform | Rust desktop build | Extra tools for the FreeRDP adapter |
| --- | --- | --- |
| Windows x64 | Rust MSVC target, Visual Studio C++ Build Tools with Windows SDK, CMake and NASM on `PATH` | PowerShell 7, Git, Ninja, the x64 VC++ redistributable files and a UCRT64 GCC toolchain with OpenSSL and zlib |
| Linux | C/C++ build tools, CMake, pkg-config, NASM, ALSA development headers, X11 or Wayland and a graphics driver | Git, Ninja, OpenSSL and zlib development headers. CUPS and OpenH264 are optional |
| macOS | Xcode Command Line Tools, macOS SDK and CMake | Git, Ninja, pkg-config and OpenSSL 3. Native session testing is pending |

On Debian or Ubuntu, this installs the build dependencies for both engines.

```sh
sudo apt-get update
sudo apt-get install build-essential git cmake ninja-build pkg-config nasm \
    libasound2-dev libssl-dev zlib1g-dev libxkbcommon-dev libxkbcommon-x11-0
```

Linux password storage uses `/usr/bin/secret-tool` from `libsecret-tools` and an unlocked keyring. The [Linux desktop test image](app/Dockerfile.test) lists additional runtime packages for a headless X11 session.

## Run the client

```sh
cargo run --locked --profile lab -p zremoteclient
```

To work on FreeRDP, the desktop scripts fetch the [pinned FreeRDP source](lab/freerdp.lock), build [the adapter](lab/rdp/adapter.c) and launch the app. A first build needs network access.

- **Windows** — Run `./scripts/desktop.ps1 -Run` from PowerShell 7. The default toolchain prefix is `C:\Strawberry\c`. Use `-Toolchain` to override it. Check [the DLL list](scripts/desktop.ps1) if using another distribution. Use `-Stage` instead of `-Run` to prepare a separate copy while the client is open.
- **Linux and macOS** — Run `bash scripts/desktop.sh`. Use `bash scripts/native.sh` to build only the adapter. Set `OPENSSL_ROOT_DIR` if needed. On macOS the script also checks Homebrew for `openssl@3`.

## Desktop identity

Edit [app/Cargo.toml](app/Cargo.toml) to change the package version, repository or the values in `[package.metadata.desktop]`. The build uses these values for the Windows resources and AppUserModelID, the macOS bundle and the Linux desktop entry and window identity. The updater and packaging scripts read the same product name and update destinations.

Keep the storage namespace in [identity.rs](app/src/identity.rs) stable. Existing profiles, workspace files and saved credentials depend on it. Changing it requires a data migration.

To inspect the local files, use `./scripts/desktop.ps1 -Stage` on Windows or `bash scripts/desktop.sh --stage` on Linux and macOS (Python 3.9 or newer). The output is under `dist/*-next`. These builds use local runtime dependencies. The macOS app uses an ad hoc signature for testing. Staging never publishes a release.

## Prepare signed updates locally

Run the staging command for your platform first. Use a new output directory for each version. The following commands build the archive on its native system. Use the actual architecture in the path. For Linux, install `squashfs-tools` and `patchelf`, then set `APPIMAGE_RUNTIME` to a trusted, checksum-verified [type 2 runtime](https://github.com/AppImage/type2-runtime) for that architecture.

```sh
# Windows x64
python scripts/update-artifacts.py dist/updates --windows dist/windows-x64-next
# Linux x64
python3 scripts/update-artifacts.py dist/updates --linux dist/linux-x86_64-next --runtime "$APPIMAGE_RUNTIME"
# macOS Apple Silicon
python3 scripts/update-artifacts.py dist/updates --macos dist/macos-aarch64-next/zRemoteClient.app
```

Put `THIRD-PARTY-NOTICES.txt` in the platform staging directory under `dist` before packaging. On macOS this file sits next to the staged app. The macOS packager copies native dependencies, signs the local bundle ad hoc and runs the headless adapter check. Review third-party licenses and notices for every platform before distributing.

Collect the final archives on the signing machine. Sign each archive with the project's local key using `./scripts/sign-update.ps1 -Artifact <package> -TauriJs <path-to-tauri.js>` in PowerShell 7 on Windows. The signer requires a compatible Tauri CLI with `--app-version`. Keep private keys outside the repository and off build hosts.

Run `python scripts/update-artifacts.py dist/updates` from a checkout with cached Cargo dependencies. It verifies the files and their `.sig` sidecars with the client's own verifier before writing `SHA256SUMS`, `dizt-updates.json` and, for stable releases, `latest.json`. Match the expected platforms and keep the signed bytes unchanged. These commands work locally and do not upload anything.

## Check a change

```sh
cargo fmt --all --check
cargo check --workspace --locked
cargo test --workspace --locked
```

The [protocol lab](lab/rdp/) can exercise four synthetic desktops and a rejected certificate fingerprint on loopback. Neither command needs credentials or a remote machine.

```sh
cargo run --locked -p zrc-lab -- --engine ironrdp --sessions 4 --keys
cargo run --locked -p zrc-lab -- --engine ironrdp --wrong-pin
```

For changes affecting both engines, the [CI workflow](.github/workflows/lab.yml) also runs an isolated Linux container.

```sh
docker build -t zrc-lab -f lab/Dockerfile .
docker run --rm --network none zrc-lab
```

## Submit a change

- Describe the user-visible problem, the platform and the steps to reproduce it. Use test connections and redact private data.
- Keep changes focused. Add a regression test when practical. For session routing, check what happens when focus moves to another panel or window.
- Keep the English and Spanish interface strings in sync in [locale.rs](app/src/locale.rs). Update both READMEs when a user-facing command changes.
- For a patch in [app/vendor](app/vendor/), preserve upstream notices and describe its purpose and source in [THIRD_PARTY.md](THIRD_PARTY.md).
- List the checks you ran and any platform you could not test. Leave build outputs and local profiles out of the pull request.
