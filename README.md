# Basalt Desktop

Basalt Desktop installs, configures and runs the [Basalt](https://github.com/jesdga95/basalt) engine, either on this
computer or on a GPU box elsewhere.

![Basalt Desktop chat refining a drawing of a pelican riding a bicycle at sunset, with the SVG preview in the Files panel on the right](docs/basalt-desktop.png)

## What’s included

- **The app** (`desktop/`, Rust and GPUI) for macOS, Windows and Linux. Its pages are first run, models, engine,
  chat, Salty, settings and machines. A chat can work in a folder: the model reads and searches it, and its edits
  (shown as a diff) and commands wait for your approval in a card above the composer (allow once, allow a command always, or deny with a reason). The files and git panel sits beside the chat. Chats are kept
  on this computer, grouped by folder. Folders are always on the computer the app runs on; the agent works there while a
  GPU box elsewhere runs the model.
- **Chat** streams as it is written, with the model's thought folded and a short title per chat. You can edit and
  resend, regenerate, branch from any reply, drop files and images in, and type ahead while a reply streams or the model
  loads. Ctrl+K searches every chat. Enter and Escape answer an approval, and Escape stops a reply.
- **Engine versions** sit side by side. The Engine page lists every release, and one click plus a confirm switches to
  one. A switch checks the config first, and rolls back by itself if the new version does not report healthy. The
  previous version stays one click away.
- **Storage and caches** (Settings) shows the conversation cache and its limits, model files with their sizes, the
  drives, and live GPU, RAM and CPU figures.
- **The agent** (`agent/`, Rust) runs beside the app on every OS, macOS included. It owns the agent loop, the workspace
  tools and approvals, the chats and their titles, and Salty (with Basalt's docs, fetched to match the connected
  machine's engine version). The app is only its screen.
- **The Manager** (`manager/`, Rust) is one small binary on each GPU machine, for Linux and Windows. It reads the
  hardware, downloads engine releases and model packs, writes `basalt_config.json` (with a diff and rollback), runs the
  engine and relays its live state. It answers only paired devices, over HTTPS with a pinned certificate.

Ways to reach a machine:

- **This PC:** the app starts its bundled Manager here and pairs with it (Windows and Linux with an NVIDIA GPU).
- **LAN:** set `"lan": true` in the box's `manager.json` (in the Manager's data folder) and restart it. It then also
  listens on its private addresses and announces itself over mDNS with its name, address and cards, so the connect screen lists it. Run
  `basalt-manager pair` on the box and type the code it prints. The code goes through SPAKE2, and the certificate is
  pinned.
- **SSH:** the app installs the Manager with your own ssh, pairs inside the session, and tunnels the connection. The
  app embeds the Manager binaries and checks the selected build against its SHA-256 digest before upload.
  It verifies the uploaded file on the machine before installation.

## Install

Download the file for your computer from [GitHub Releases](https://github.com/jesdga95/basalt-desktop/releases).
The 0.1.0 builds are not code signed (no Apple notarization, no Windows publisher certificate), so each system warns
once on the first launch. Basalt never turns off a system security check for you. Each release lists the SHA-256 of
every file in the signed `release.json` if you want to check your download.

- **Windows:** run `Basalt-windows-x64-Setup.exe`. Microsoft Defender SmartScreen shows "Windows protected your PC"
  and "Microsoft Defender SmartScreen prevented an unrecognized app from starting". Select **More info**, then
  **Run anyway**. It installs for your user, with no administrator prompt.
- **macOS (Apple silicon):** open `Basalt-macos-arm64.dmg` and drag Basalt to Applications. The first launch shows
  "Basalt Not Opened" with only **Done** and **Move to Trash**, because Apple cannot check the app. Select **Done**,
  open System Settings, Privacy & Security, scroll to Security, select **Open Anyway** next to Basalt and confirm
  with your password. On macOS 14 and earlier, Control-click Basalt and choose **Open** instead. This is needed once per download.
- **Linux (x86_64):** make `Basalt-linux-x64.AppImage` executable (`chmod +x`) and run it from a folder you can
  write to, so it can update itself.

Basalt then checks for updates in the background and installs them when you quit. See
[Updates](docs/updates.md) for busy machines and manual installs.

## Updates

Packaged releases download verified updates in the background and install them on quit.
Settings → About also offers a manual check and restart. A local launch uses the bundled helpers.
When you connect over SSH, Desktop updates an older Manager once the machine is idle, keeping your pairing.
[Update and recovery instructions](docs/updates.md) cover first launch, busy machines and manual installs.

## Build and run

Stage the platform builds as described in [Building and releasing](docs/building.md), then run the following from the repository root.

```sh
cargo xtask run
```

Use `cargo xtask dist` to package and verify a release in `target/dist/`. On macOS the
release app is `target/desktop/Basalt.app`. [CI artifacts](docs/building.md#github-actions)
include the desktop packages and the Manager and Agent builds. The desktop, helper
binaries, integration tests and build tooling share a single Cargo workspace.

## Docs

- [Protocol](docs/protocol.md): the Manager's routes and stream.
- [Pairing](docs/pairing.md)
- [Building and releasing](docs/building.md)
- [Contributing](CONTRIBUTING.md)

MIT licensed.
