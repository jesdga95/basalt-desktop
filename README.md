# Basalt Desktop

Basalt Desktop installs, configures and runs the [Basalt](https://github.com/jesdga95/basalt) engine, either on this
computer or on a GPU box elsewhere. It has two parts:

- **The app** (`app/`, Electron and TypeScript) for macOS, Windows and Linux. Its pages are first run, models, engine,
  chat, Salty, settings and machines. A chat can work in a folder: the model reads and searches it, and its edits
  (shown as a diff) and commands wait for your approval. The files and git panel sits beside the chat. Chats are kept
  on this computer, grouped by folder. Tools follow the folder: a folder on this PC is served by this PC's Manager
  even while a GPU box elsewhere runs the model.
- **Chat** streams as it is written, with the model's thought folded and a short title per chat. You can edit and
  resend, regenerate, branch from any reply, drop files and images in, and type ahead while a reply streams or the model
  loads. Ctrl+K searches every chat. Enter and Escape answer an approval, and Escape stops a reply.
- **Engine versions** sit side by side. The Engine page lists every release, and one click plus a confirm switches to
  one. A switch checks the config first, and rolls back by itself if the new version does not report healthy. The
  previous version stays one click away.
- **Storage and caches** (Settings) shows the conversation cache and its limits, model files with their sizes, the
  drives, and live GPU, RAM and CPU figures.
- **The Manager** (`manager/`, Rust) is one small binary on each GPU machine, for Linux and Windows. It reads the
  hardware, downloads engine releases and model packs, writes `basalt_config.json` (with a diff and rollback), runs the
  engine and relays its live state. It answers only paired devices, over HTTPS with a pinned certificate.

Ways to reach a machine:

- **This PC:** on a PC with an NVIDIA GPU the app starts a Manager here and pairs with it. A Mac, or a PC without a GPU,
  opens on "Connect to the PC with your NVIDIA GPU." and never runs Basalt itself.
- **LAN:** set `"lan": true` in the box's `manager.json` (in the Manager's data folder) and restart it. It then also
  listens on its private addresses and announces itself over mDNS with its name, address and cards, so the connect screen lists it. Run
  `basalt-manager code` on the box (it prints the code that is open, or a new one) and type it; `basalt-manager pair`
  always makes a new one. The code goes through SPAKE2, and the certificate is
  pinned.
- **SSH:** the app installs the Manager with your own ssh, pairs inside the session, and tunnels the connection. The
  app carries every Manager build in its own resources (`tools/bundle-managers.mjs` puts them there when it is packaged)
  and copies the box's build over ssh after checking its SHA-256; it downloads nothing.

## Try it

There is no signed release yet, so both ways below use builds from this repo or from CI.

**Linux (from a checkout, no sudo):**

```sh
cargo build --release -p basalt-manager
cd app && npm ci && npm run build
BASALT_MANAGER_BIN=$PWD/../target/release/basalt-manager ./node_modules/electron/dist/electron --no-sandbox .
```

- `--no-sandbox` is needed until Electron's `chrome-sandbox` helper is owned by root with mode 4755, or an AppArmor
  profile allows user namespaces. Both steps need sudo. The installed .deb sets up the helper itself.
- The app keeps device tokens in the desktop keyring (GNOME Keyring or KWallet) and refuses to pair without one, so run
  it inside a desktop session.
- Then: Machines, Use this PC, and follow the first run page.

**Windows:**

1. From the latest green CI run, download two artifacts: `app-windows-latest` (the NSIS installer) and
   `basalt-manager-windows-x64.exe`. For example:
   `gh run download -R jesdga95/basalt-desktop -n app-windows-latest -n basalt-manager-windows-x64.exe`
2. Run `Basalt-Desktop-0.1.0-win-x64.exe`. It is unsigned, so SmartScreen asks first: choose More info, then Run anyway.
   It installs for this user without admin rights.
3. Start the app with the Manager you downloaded, from PowerShell:

   ```powershell
   $env:BASALT_MANAGER_BIN = "$HOME\Downloads\basalt-manager-windows-x64.exe"
   & "$env:LOCALAPPDATA\Programs\Basalt\Basalt.exe"
   ```

4. Machines, then Use this PC. Without an NVIDIA card the first run page says so. Pair a GPU box by LAN or SSH instead.

## Build and run

```sh
cargo build --release -p basalt-manager          # target/release/basalt-manager
cd app && npm ci && npm run build && npx electron .
```

To use a Manager you built yourself instead of the signed download, set:

- `BASALT_MANAGER_BIN=<path>`
- `BASALT_MANAGER_ARGS="--data-dir <dir>"`

Tests:

- `cargo test`
- `cd app && npm test && npm run lint`

Headless smoke (Linux), which drives the built app and writes screenshots:

```sh
cd app && BASALT_E2E_USER_DATA=<dir> BASALT_MANAGER_BIN=<manager> BASALT_MANAGER_ARGS="--data-dir <dir>" \
  ./node_modules/electron/dist/electron --no-sandbox --ozone-platform=headless --ozone-override-screen-size=1440,900 \
  test/e2e/drive.cjs test/e2e/plan-setup.cjs <shots dir>
```

Other plans:

- `plan-nogpu.cjs`: what CI runs on Linux and Windows runners. It pairs by address with a GPU-less Manager that
  `test/e2e/box.sh <dir> <port> bare` starts on 127.0.0.1.
- `plan-remote.cjs`: the whole onboarding against `test/e2e/box.sh <dir> <port>` (a stand-in RTX 5090 and engine): the
  connect list, a code pasted through the real clipboard in four forms, the welcome, setup, Ready with the speed measured
  from the stream, and the chat. `BASALT_E2E_FOUND` stands in for what mDNS would list.
- `plan-onboard16.cjs`: a 16 GB card, and a pack already in the Downloads folder.
- `plan-ssh.cjs`: installs over SSH. `test/e2e/ssh-testbox.sh <dir>` (with `MANAGER_PORT` if 7443 is taken) starts a throwaway sshd as the current user, with
  its own HOME and stand-ins for systemctl and loginctl. It prints the env the plan reads.
- `plan-live.cjs` needs a GPU. It installs and starts the recommended setup, then chats, asks Salty and stops the engine.
- `plan-salty-entry.cjs` needs a GPU and a configured model. It asks Salty for a config change and opens it as a diff.
- `plan-switch.cjs`: switches between fake engine builds, one of which fails and must roll back. CI runs it on Linux.
- `plan-helper.cjs` needs a GPU. It asks a folder chat a question that suits two helpers working in parallel.
- A plan can call `record(dir)` to capture frames for a screen recording, then join them with
  `ffmpeg -f concat -i <dir>/list.txt`.

## Docs

- [Protocol](docs/protocol.md): the Manager's routes and stream.
- [Pairing](docs/pairing.md)
- [Building and releasing](docs/building.md)
- [Contributing](CONTRIBUTING.md)

MIT licensed.
