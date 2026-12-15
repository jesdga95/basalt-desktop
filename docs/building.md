# Building Basalt Desktop

Three pieces: the Basalt agent (Rust, `agent/`, runs beside the app on every OS), the Basalt Manager (Rust, `manager/`, runs
on the GPU box) and the app (Electron and TypeScript, `app/`, the screen only). `common/` holds what the two Rust binaries
share. `tools/fake-engine` is a stand-in engine for the end-to-end tests, never released; `tools/sign` builds
`basalt-sign`, kept for the signed manifests the update work will use.

## Prerequisites

- Rust stable through rustup (`cargo`, `rustfmt`, `clippy`).
- Node 24 and npm.
- For the static Linux Manager: the `x86_64-unknown-linux-musl` target (`rustup target add x86_64-unknown-linux-musl`)
  and a C compiler for it. `musl-tools` (package, needs root) provides `musl-gcc`. Without it, any gcc works:
  set `CC_x86_64_unknown_linux_musl=gcc`.
- Windows: Visual Studio Build Tools (MSVC) for the Manager.
- Running Electron as a normal user on Linux may need `--no-sandbox` where the setuid sandbox is not set up.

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

```sh
cd app
npm ci
npm run lint
npm test
npm run build      # bundles src/ into dist/
npm start          # build and run
```

## Packaging

`app/electron-builder.yml` holds the packaging config. Output goes to `app/release/`, named
`Basalt-Desktop-<version>-<os>-<arch>.<ext>`. Only `dist/` and `resources/bin/` go into the package: the agent and the Manager for
windows-x64, linux-x64, macos-arm64 and macos-x64, laid out as `bin/<os>-<arch>/basalt-agent` and `basalt-manager`
(CI downloads them from the `rust` jobs; `app/resources/bin/` is not in git). The agent of the installer's own OS runs;
the Managers serve local mode and the SSH install, which copies the box's own build over. Nothing is downloaded at run
time. For development, `BASALT_AGENT_BIN` and `BASALT_MANAGER_BIN` name builds for this OS. Electron locales are trimmed to en-US, compression is maximum and the
app code is in an asar archive.

| OS      | Command            | Output                                         |
|---------|--------------------|------------------------------------------------|
| Linux   | `npm run dist:linux` | AppImage, deb (x64)                          |
| Windows | `npm run dist:win`   | NSIS installer (per-user, no admin), msi (x64) |
| macOS   | `npm run dist:mac`   | dmg for arm64 and x64                        |

Each OS builds its own packages (the msi needs WiX on Windows, which electron-builder downloads). The macOS build is
ad-hoc signed (identity `-`) so Apple Silicon will run it; it is not notarized, so Gatekeeper asks the user to
approve it on first launch.

Installer size is dominated by the Electron runtime (the unpacked app is about 270 MB, of which the Electron binary is
about 230 MB); the Linux AppImage and deb come to roughly 99 MB each. The app code itself is a few kilobytes.

## CI

`.github/workflows/ci.yml` runs on every push and pull request:

- `rust` on Ubuntu, Windows and macOS: fmt, clippy, tests for the whole workspace, release builds of the agent and the
  Manager for every platform the installers carry (musl on Linux; arm64 and x64 on the macOS runner), and the
  stand-in engine.
- `app` on Ubuntu, Windows and macOS: lays every platform's binaries into `app/resources/bin/`, then `npm ci`, lint,
  tests, build, electron-builder, artifact upload.
- `smoke` on Ubuntu, Windows and macOS (no GPU): the built app with the real agent and Manager. `plan-agent.cjs` runs the
  chat, approvals, stop, helpers and Salty against the stand-in engine; on Linux and Windows `plan-nogpu.cjs` walks every
  page, and on Linux the older-driver, engine-switch, file-picker and SSH-install plans run too.

Cargo and npm downloads are cached.

## Releasing

Push a tag `vX.Y.Z`. `.github/workflows/release.yml` runs `ci.yml`, then downloads the installers and creates a draft
GitHub release with them. Review the draft and publish it by hand.

### Local Linux release test

```sh
scripts/release-local.sh OUT_DIR
```

Builds the static agent and Manager, then the AppImage and deb into `OUT_DIR/files`.

## Needs a person or another machine

- The Windows and macOS jobs run only on GitHub runners; the msi, NSIS and dmg targets are untested elsewhere.
- Windows code signing and Apple notarization are not set up (installers show SmartScreen and Gatekeeper warnings).
- Installing `musl-tools` on a machine that lacks a musl-targeting compiler.

## The GPUI frontend (`desktop/`, branch `gpui`)

A second, all-Rust frontend on [GPUI](https://github.com/zed-industries/gpui) (the framework behind Zed)
replaces the Electron shell: it starts the bundled agent, pairs with Managers (local, LAN by code, or over
SSH), and draws the same pages (first run, machines, models, engine, chat, Salty, settings) plus the Files
and Changes panel. It talks to the same agent and Manager protocols; nothing there changed.

```sh
cargo build --release -p basalt-desktop
cp target/x86_64-unknown-linux-musl/release/basalt-agent app/resources/bin/linux-x64/   # or set BASALT_AGENT_BIN
cp target/x86_64-unknown-linux-musl/release/basalt-manager app/resources/bin/linux-x64/ # or set BASALT_MANAGER_BIN
./target/release/basalt-desktop
```

On Linux the build links the Wayland, XKB and XCB libraries (`libwayland-dev`, `libxkbcommon-dev`,
`libxkbcommon-x11-dev`, `libxcb1-dev`); pairing needs an OS keychain (GNOME Keyring or KWallet through the
Secret Service), as the Electron app does. GPUI is pre-1.0, so `desktop/Cargo.toml` pins it and the tree
carries one vendored fix: `third_party/xattr` (see the `[patch.crates-io]` note in the workspace
`Cargo.toml`). Data lives in the same folder as the Electron app's (`~/.config/Basalt` on Linux), but device
tokens are kept by machine id in the keychain, so a machine paired in the Electron app is paired again here
once.
