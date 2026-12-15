# Building Basalt Desktop

Three pieces: the Basalt agent (Rust, `agent/`, runs beside the app on every OS), the Basalt Manager (Rust, `manager/`, runs
on the GPU box) and the desktop (Rust and GPUI, `app/native/`). `common/` holds what the two Rust binaries
share. `tools/fake-engine` is a stand-in engine for the end-to-end tests, never released; `tools/sign` builds
`basalt-sign`, kept for the signed manifests the update work will use.

## Prerequisites

- Rust stable through rustup (`cargo`, `rustfmt`, `clippy`).
- Node 24 and npm.
- For the static Linux Manager: the `x86_64-unknown-linux-musl` target (`rustup target add x86_64-unknown-linux-musl`)
  and a C compiler for it. `musl-tools` (package, needs root) provides `musl-gcc`. Without it, any gcc works:
  set `CC_x86_64_unknown_linux_musl=gcc`.
- Windows: Visual Studio Build Tools (MSVC) for the Manager.
- Linux requires the GPUI development libraries listed in CI and `libsecret-tools` with an unlocked keyring for pairing.

## Agent and Manager

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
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

## App

Stage the trusted build artifacts from the same revision under `app/resources/bin/`. CI creates them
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
node tools/bin-manifest.mjs
cd app
npm ci
npm run build
npm start
```

The build refreshes the local Agent and Manager from source. Launch the resulting executable directly
from `app/native/target/debug/` or open `Basalt.app` on macOS. It uses the OS data directory under
`Basalt GPUI`. The desktop extracts the selected helper into a private, checksum-specific cache when
needed. Pairing uses Keychain on macOS, Credential Manager on Windows and Secret Service on Linux.
The native pairing file is `paired-machines.json`. Earlier profiles need to pair again.

## Checks

```sh
cd app
npm run lint
npm test
cargo fmt --manifest-path native/Cargo.toml --check
cargo clippy --manifest-path native/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path native/Cargo.toml --locked
npm run test:native
npm run verify:native
```

The integration runs a temporary loopback Manager, the embedded Agent and a stand-in engine.
The installer test substitutes local SSH and SCP commands. On macOS, add `-- --launch` to the
verification command to launch an isolated app copy with only system tools on PATH.

## Distribution

Run `npm run dist` in `app/`. The release executable is under `native/target/release/`.
The platform artifact in `release/` is a macOS DMG, a portable Windows executable or a Linux tarball.
Run `npm run verify:native -- --release --all` to verify all four Manager payloads.
The Mac bundle is ad-hoc signed. Developer ID signing, notarization and Windows signing are separate release steps.
A version tag runs CI and collects the desktop artifacts into a draft release.
