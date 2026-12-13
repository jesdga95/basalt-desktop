# Building Basalt Desktop

Two pieces build separately: the Basalt Manager (Rust, `manager/`) and the app (Electron and TypeScript, `app/`).
`tools/sign` builds `basalt-sign`, which writes and signs the release manifest.

## Prerequisites

- Rust stable through rustup (`cargo`, `rustfmt`, `clippy`).
- Node 24 and npm.
- For the static Linux Manager: the `x86_64-unknown-linux-musl` target (`rustup target add x86_64-unknown-linux-musl`)
  and a C compiler for it. `musl-tools` (package, needs root) provides `musl-gcc`. Without it, any gcc works:
  set `CC_x86_64_unknown_linux_musl=gcc`.
- Windows: Visual Studio Build Tools (MSVC) for the Manager.
- Running Electron as a normal user on Linux may need `--no-sandbox` where the setuid sandbox is not set up.

## Manager

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release -p basalt-manager                                        # host build
cargo build --release -p basalt-manager --target x86_64-unknown-linux-musl     # static Linux build
cargo build --release -p basalt-manager --target x86_64-pc-windows-msvc        # on Windows
```

Release names: `basalt-manager-linux-x64` (static musl) and `basalt-manager-windows-x64.exe`. The release profile
optimises for size and strips symbols.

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
`Basalt-Desktop-<version>-<os>-<arch>.<ext>`. Only `dist/` and `resources/release.pub` (the pinned public key, copied
from `keys/release.pub`) go into the package; Electron locales are trimmed to en-US, compression is maximum and the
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

- `manager` on Ubuntu and Windows: fmt, clippy, tests, release build (musl on Linux), artifact upload.
- `app` on Ubuntu, Windows and macOS: `npm ci`, lint, tests, build, electron-builder, artifact upload.

Cargo and npm downloads are cached.

## Releasing

Push a tag `vX.Y.Z`. `.github/workflows/release.yml` runs `ci.yml`, then on one runner it:

1. downloads every artifact into one folder,
2. builds `basalt-sign` and writes `release.json` (name, size, sha256 and download URL of each file, with the base URL
   `https://github.com/<repo>/releases/download/<tag>`),
3. signs it with the secret `BASALT_SIGN_KEY` (the contents of the secret key file) into `release.json.minisig`,
4. verifies the signature against `keys/release.pub`,
5. creates a draft GitHub release with every artifact, `release.json` and `release.json.minisig`.

Review the draft and publish it by hand.

### Local Linux release test

```sh
scripts/release-local.sh KEY_FILE OUT_DIR [VERSION]
```

Builds the static Manager and the AppImage and deb into `OUT_DIR/files`, then writes, signs and verifies
`OUT_DIR/release.json`. Pass a development key; never put a key inside the repository.

## Needs a person or another machine

- The real release key: generate it with `basalt-sign keygen`, replace `keys/release.pub` and `app/resources/release.pub`,
  keep the secret key offline and store it as the `BASALT_SIGN_KEY` repository secret.
- The Windows and macOS jobs run only on GitHub runners; the msi, NSIS and dmg targets are untested elsewhere.
- Windows code signing and Apple notarization are not set up (installers show SmartScreen and Gatekeeper warnings).
- Installing `musl-tools` on a machine that lacks a musl-targeting compiler.
