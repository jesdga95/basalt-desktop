# Building Basalt Desktop

Three pieces: the Basalt agent (Rust, `agent/`, runs beside the app on every OS), the Basalt Manager (Rust, `manager/`, runs
on the GPU box) and the desktop (Rust and GPUI, `desktop/`). `common/` holds what the two Rust binaries
share. `tools/fake-engine` is a stand-in engine for the end-to-end tests, never released; `tools/sign` builds
`basalt-sign`, kept for the signed manifests the update work will use.

## Prerequisites

- Rust stable through rustup (`cargo`, `rustfmt`, `clippy`).
- For the static Linux Manager: the `x86_64-unknown-linux-musl` target (`rustup target add x86_64-unknown-linux-musl`)
  and a C compiler for it. `musl-tools` (package, needs root) provides `musl-gcc`. Without it, any gcc works:
  set `CC_x86_64_unknown_linux_musl=gcc`.
- Windows: Visual Studio Build Tools (MSVC) for the Manager.
- Linux requires the GPUI development libraries listed in CI and `libsecret-tools` with an unlocked keyring for pairing.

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

## Desktop

Stage the trusted build artifacts from the same revision under `desktop/bundle/`. CI creates them
in the Rust jobs and combines the artifacts before building the desktop. The folders are ignored by Git.

| Folder | Manager | Agent |
|---|---|---|
| linux-x64 | basalt-manager | basalt-agent |
| windows-x64 | basalt-manager.exe | basalt-agent.exe |
| macos-arm64 | basalt-manager | basalt-agent |
| macos-x64 | basalt-manager | basalt-agent |

Local builds require Linux x64 and both Mac Managers. Include Windows x64 whenever available.
CI requires all four. Only the host Agent is embedded. Generate the manifest once after staging
trusted files. The native build rejects mismatched digests and binary formats.

```sh
cargo xtask manifest
cargo xtask run
```

Run commands from the workspace root. `cargo xtask stage` rebuilds the host Agent and Manager
and updates their entries, preserving digests of cross builds. `cargo xtask build` stages
the host helpers and builds the debug desktop. `cargo xtask run` also launches it.
The executable is in `target/debug/` with a `Basalt.app` bundle on macOS.

The desktop uses the OS data directory under `Basalt GPUI`. It extracts the selected
helper into a private checksum-specific cache. Pairing uses Keychain on macOS, Credential
Manager on Windows and Secret Service on Linux. The pairing file is `paired-machines.json`.

## Checks

```sh
scripts/check.sh
```

This checks formatting, stages the host helpers, runs Clippy and tests the workspace.
`cargo xtask integration` runs just the model-free session with a temporary loopback
Manager, the embedded Agent and a stand-in engine. The installer test uses local SSH and SCP
stand-ins. [Visual checks](visual-parity.md) use an isolated fixture.

## Distribution

```sh
cargo xtask dist
cargo xtask verify --launch  # macOS only
```

The desktop profile in `target/desktop/` keeps the GPUI release settings separate from the
size-optimized helper binaries. Packaging writes a DMG, Windows executable or Linux tarball
to `target/dist/` and verifies the embedded binaries. `cargo xtask verify` repeats the checks.
On macOS, `--launch` tests a temporary app copy with an isolated profile and system tools only.

CI uses `cargo xtask dist --all` with trusted, prebuilt artifacts for every platform.
This preserves the Linux musl builds and requires all four Manager targets. The Mac bundle
is ad-hoc signed. Developer ID signing, notarization and Windows signing are separate release
steps. A version tag collects the desktop artifacts into a draft release.
