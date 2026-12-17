# Building Basalt Desktop

The Cargo workspace builds the GPUI desktop (`desktop/`), its local Agent (`agent/`) and the
Manager that runs on a GPU machine (`manager/`). The services share `common/`. The `xtask/`
crate stages binaries, runs the integration fixture and packages the desktop. The stand-in
engine in `tools/fake-engine/` runs only during tests.

## Prerequisites

- Rust stable through rustup (`cargo`, `rustfmt`, `clippy`).
- For the static Linux Manager: the `x86_64-unknown-linux-musl` target (`rustup target add x86_64-unknown-linux-musl`)
  and a C compiler for it. `musl-tools` (package, needs root) provides `musl-gcc`. Without it, any gcc works:
  set `CC_x86_64_unknown_linux_musl=gcc`.
- Windows requires Visual Studio Build Tools with MSVC, the Windows SDK, CMake and NASM.
  On x64, setting `AWS_LC_SYS_PREBUILT_NASM=1` uses the pinned dependency's prebuilt objects if NASM is absent.
- macOS requires Xcode command line tools. Interactive HTML previews use the system WebKit
  on macOS. Other platforms show HTML source. Benchmark cards render and export natively
  on all three platforms using the bundled fonts and artwork.
- Linux requires the GPUI development libraries listed in CI. Packaging also needs the static keyboard libraries:
  `scripts/xkb-static.sh DIR` (meson >= 1.4, ninja and bison) builds pinned libxkbcommon and libxcb-xkb archives, and
  `BASALT_XKB_STATIC=DIR` links them in place of the shared libraries, which a stock desktop install lacks.

## Agent and Manager

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --exclude basalt-desktop --all-targets -- -D warnings
cargo test --locked --workspace --exclude basalt-desktop
cargo build --release -p basalt-agent -p basalt-manager                                      # host build
cargo build --release -p basalt-agent -p basalt-manager --target x86_64-unknown-linux-musl   # static Linux build
cargo build --release -p basalt-agent -p basalt-manager --target x86_64-pc-windows-msvc      # on Windows
cargo build --release -p basalt-agent -p basalt-manager --target aarch64-apple-darwin       # on a Mac (and x86_64-apple-darwin)
```

The binaries are `basalt-agent` and `basalt-manager` (`.exe` on Windows). The release profile optimises for size and
strips symbols.

## Data folders

Each keeps its state in one folder, by the OS's pattern; `--data-dir` picks another.

| | Linux | macOS | Windows |
|---|---|---|---|
| Agent | `$XDG_DATA_HOME/basalt-agent`, else `~/.local/share/basalt-agent` | `~/Library/Application Support/Basalt/Agent` | `%LOCALAPPDATA%\Basalt\Agent` |
| Manager | `$XDG_DATA_HOME/basalt-manager`, else `~/.local/share/basalt-manager` | `~/Library/Application Support/Basalt/Manager` | `%LOCALAPPDATA%\Basalt\Manager` |

The Manager notes each pack it downloads in `downloads.json` in its folder, so removing Basalt deletes only those from a
models folder the user picked. Desktop's own data is `Basalt Desktop` in the OS's data folder (`BASALT_NATIVE_PROFILE`
picks another); its Agent runs with that folder's `agent` and `chats`, not the Agent folder above.

## Desktop

Stage trusted builds from the same revision under `desktop/bundle/`. For a manual build, copy
the binaries from `target/<rust-target>/release/` into the corresponding folder below.
For a CI build, extract the three `bin-*` artifacts together into `desktop/bundle/`,
preserving their platform folders. Git ignores the staged binaries.

| Folder | Manager | Agent |
|---|---|---|
| linux-x64 | basalt-manager | basalt-agent |
| windows-x64 | basalt-manager.exe | basalt-agent.exe |
| macos-arm64 | basalt-manager | basalt-agent |
| macos-x64 | basalt-manager | basalt-agent |

Local builds require the Linux x64 and both Mac Managers. The Windows x64 Manager is required on
Windows and included whenever staged on other hosts. The build embeds only the host Agent.
Generate the manifest once after staging trusted files. The native build rejects mismatched
digests and binary formats.

```sh
cargo xtask manifest
cargo xtask run
```

Run commands from the workspace root. `cargo xtask stage` rebuilds the host Agent and Manager
and updates their entries, preserving digests of cross builds. `cargo xtask build` stages
the host helpers and builds the debug desktop. `cargo xtask run` also launches it.
The executable is in `target/debug/` with a `Basalt.app` bundle on macOS.

The desktop uses the OS data directory under `Basalt Desktop`. It extracts the selected
helper into a private checksum-specific cache. Pairing uses Keychain on macOS, Credential
Manager on Windows and the Secret Service (GNOME Keyring, KWallet) over D-Bus on Linux, which shows its own prompt
when the keyring is locked. A Linux session without a Secret Service keeps the tokens in `device-tokens.json`
(mode 0600) in the data folder instead. The pairing file is `paired-machines.json`.

On Linux the desktop adds itself to the app menu at startup: `com.basaltllm.desktop.desktop` in
`$XDG_DATA_HOME/applications` (else `~/.local/share/applications`) and its icon in `icons/hicolor/<size>/apps/` there.
It rewrites the entry only when the binary moved (`Exec` differs) or the entry came from another version
(`X-Basalt-Version`), so edits to other keys stay; Remove Basalt deletes both. Runs with `BASALT_NATIVE_PROFILE` set
leave the menu alone.

## Checks

```sh
scripts/check.sh
```

This checks formatting, stages the host helpers, runs Clippy and tests the workspace.
`cargo xtask integration` runs just the model-free session with a temporary loopback
Manager, the embedded Agent and a stand-in engine. The installer test uses local SSH and SCP
stand-ins.

## Distribution

```sh
cargo xtask dist
cargo xtask verify --launch  # macOS only
```

The desktop profile in `target/desktop/` keeps the GPUI release settings separate from the
size-optimized helper binaries. Packaging writes a DMG, Windows executable or Linux tarball
to `target/dist/` and verifies the embedded binaries. On Linux it also checks that the desktop needs no shared
library beyond glibc, libgcc and libxcb, so packaging without `BASALT_XKB_STATIC` fails. `cargo xtask verify` repeats
the checks.
On macOS, `--launch` tests a temporary app copy with an isolated profile and system tools only.

For a self-updating installation, run the following after `cargo xtask dist` on a native release target.
This requires the .NET 10 SDK, Bash and Python 3 on the build machine. End users do not need the SDK.

```sh
dotnet tool install --global vpk --version 1.2.161
scripts/package-updates.sh
```

Every package carries `LICENSE` and `THIRD_PARTY_LICENSES`. Regenerate the latter after a dependency change with
`cargo install cargo-about --locked --features cli`, then
`cargo about generate --locked -c tools/licenses/about.toml --all-features --workspace tools/licenses/about.hbs -o THIRD_PARTY_LICENSES`.
A license outside the accepted list in `about.toml` fails the run and needs a decision.

The Mac bundle is ad-hoc signed. Read the [release checklist](updates.md#maintainer-checklist)
before distributing a build.

## GitHub Actions

When enabling automated builds, enable both **ci** and **release** in the repository's
Actions tab. Use **ci → Run workflow** on `main` to verify the builds without creating a tag.
CI also runs for pull requests and pushes to `main`.

The helper jobs upload `bin-ubuntu-latest`, `bin-windows-latest` and `bin-macos-latest`.
The Mac artifact contains both Apple Silicon and Intel helpers. Each desktop job runs
`cargo xtask dist --all` with the staged binaries, preserving the static Linux build.
It verifies all four Managers and the host Agent inside the executable, then compares
that executable with the one in the package.

| Desktop | CI artifact | Release file |
|---|---|---|
| Linux x64 | `app-ubuntu-24.04` | `Basalt-linux-x64.AppImage` |
| Windows x64 | `app-windows-latest` | `Basalt-windows-x64-Setup.exe` |
| macOS Apple Silicon | `app-macos-latest` | `Basalt-macos-arm64.dmg` |

Each artifact includes the installer and the matching full Velopack package in `target/release-assets/`.
CI applies a package to an older installation on Linux and macOS. The Linux helper job also tests Manager
replacement, a failed start and rollback with a temporary home and no GPU. The release workflow creates
a signed manifest and prepares a draft. See [Updates](updates.md) for signing, promotion and recovery.
