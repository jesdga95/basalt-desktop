# Basalt Desktop

Basalt Desktop installs, configures and runs the [Basalt](https://github.com/jesdga95/basalt) engine, either on this
computer or on a GPU box elsewhere.

![Basalt Desktop chat refining a drawing of a pelican riding a bicycle at sunset, with the SVG preview in the Files panel on the right](docs/basalt-desktop.png)

## What’s included

- **The app** (`desktop/`, Rust and GPUI) for macOS, Windows and Linux. Its pages are first run, models, engine,
  chat, Salty, settings and machines. A chat can work in a folder: the model reads and searches it, and its edits
  (shown as a diff) and commands wait for your approval in a card above the composer (allow once, allow a command always, or deny with a reason).
  Shift+Tab switches the chat between Ask, Plan (it reads and hands in a plan, and changes no file until you say Go ahead) and
  Auto. When a choice is yours the model asks, and you pick an answer or write your own. The files and git panel sits beside the chat. Chats are kept
  on this computer, grouped by folder. Folders are always on the computer the app runs on; the agent works there while a
  GPU box elsewhere runs the model.
- **Chat** streams as it is written, with the model's thought folded and a short title per chat. You can edit and
  resend, regenerate, branch from any reply, drop files and images in, and type ahead while a reply streams or the model
  loads. Ctrl+K searches every chat. Ctrl with +, - and 0 zooms the window (Cmd on a Mac). Enter and Escape answer an approval, and Escape stops a reply.
- **Browser** in a folder chat lets the model open HTTP(S) pages, read visible text, click numbered controls,
  fill ordinary text or search fields, and scroll. Open **Browser** in the chat toolbar and ask it to visit a URL
  in Ask or Auto mode. A blue pointer marks the proposed click or fill target. Each action needs approval,
  even in Auto. You can review up to four reads and scrolls together. Clicks and fills always need individual
  approval. Desktop uses an installed Chrome, Chromium or Edge in a temporary profile private to the chat.
  Page text and model tool arguments can appear in chat history and go to the selected model.
  Keep credentials out of the chat. Only visit sites you trust.
  Hover over an icon for its label. Use the corner arrows to expand or restore the panel. The first click
  on the page takes control without activating a link. Then click, type, scroll, navigate history, duplicate
  or switch tabs, and toggle temporary bookmarks. **Resume model** discards the pending browser action
  so the model can request a fresh read. Hiding the panel keeps manual control. Reopen it from the chat
  toolbar or stop the reply to end the session.
  Select the clock icon to keep tabs, bookmarks and site logins for five minutes after a successful reply.
  Reopen Browser in the same chat before sending the next request to reuse the session. Sites can continue
  running during that time. Select the highlighted clock again to restore automatic cleanup.
  Some sites require verification or decline automated browsers.
- **Engine versions** sit side by side. The Engine page lists every release, and one click plus a confirm switches to
  one. A switch checks the config first, and rolls back by itself if the new version does not report healthy. The
  previous version stays one click away.
- **Switching models** from Engine or Models asks for confirmation when another model is loaded.
  If the switch fails and leaves the engine empty, Desktop tries once to reload the previous model when there was
  one awake model and no active work. Check the fit warning before switching. Hover over **Failed** on Engine for the reason or next step.
- **Storage and caches** (Settings) shows the conversation cache and its limits, model files with their sizes, the
  drives, and live GPU, RAM and CPU figures.
- **The agent** (`agent/`, Rust) runs beside the app on every OS, macOS included. It owns the agent loop, the workspace
  tools and approvals, the chats and their titles, and Salty (with Basalt's docs, fetched to match the connected
  machine's engine version). The app is only its screen.
- **The Manager** (`manager/`, Rust) is one small binary on each GPU machine, for Linux and Windows. It reads the
  hardware, downloads engine releases and model packs, writes `basalt_config.json` (with a diff and rollback), runs the
  engine and relays its live state. It answers only paired devices, over HTTPS with a pinned certificate. It checks
  each engine release from 0.8.0 on against that release's signed manifest before extracting it.

Ways to reach a machine:

- **This PC:** the app starts its bundled Manager here and pairs with it (Windows and Linux with an NVIDIA Blackwell GPU).
- **LAN:** set `"lan": true` in the box's `manager.json` (in the Manager's data folder) and restart it. It then also
  listens on its private addresses and announces itself over mDNS with its name, address and cards, so the connect screen lists it. Run
  `basalt-manager pair` on the box and type the code it prints. The code goes through SPAKE2, and the certificate is
  pinned.
- **SSH:** the app installs the Manager with your own ssh, pairs inside the session, and tunnels the connection. The
  app embeds the Manager binaries and checks the selected build against its SHA-256 digest before upload.
  It verifies the uploaded file on the machine before installation.

## Requirements

- **The app:** macOS on Apple silicon, Windows 10 or later on x64, or Linux on x86_64 (Ubuntu 24.04, or a distribution as
  recent). There are no builds for Intel Macs, Windows on Arm or Linux on Arm. The app needs no GPU of its own.
- **The computer that runs the models:** Linux or Windows on x64, with an NVIDIA Blackwell GPU (RTX 50 series or a
  workstation or data center Blackwell card) and an NVIDIA driver of the R580 branch or newer. It can be the same
  computer as the app, or another one that the app reaches over SSH or the network.

## Install

Download the file for your computer from [GitHub Releases](https://github.com/jesdga95/basalt-desktop/releases).

The builds are not code signed for the operating system. The Mac app carries only an ad-hoc signature and has no Apple
notarization. The Windows installer has no publisher certificate. The Linux AppImage has no signature. Each system
warns once on the first launch. Basalt never turns off a system security check for you.

- **Windows:** run `Basalt-windows-x64-Setup.exe`. Microsoft Defender SmartScreen shows "Windows protected your PC"
  and "Microsoft Defender SmartScreen prevented an unrecognized app from starting". Select **More info**, then
  **Run anyway**. It installs for your user, with no administrator prompt.
- **macOS (Apple silicon):** open `Basalt-macos-arm64.dmg` and drag Basalt to Applications. The first launch shows
  "Basalt Not Opened" with only **Done** and **Move to Trash**, because Apple cannot check the app. Select **Done**,
  open System Settings, Privacy & Security, scroll to Security, select **Open Anyway** next to Basalt and confirm
  with your password. On macOS 14 and earlier, Control-click Basalt and choose **Open** instead. This is needed once per download.
- **Linux (x86_64):** make `Basalt-linux-x64.AppImage` executable (`chmod +x`) and run it from a folder you can
  write to, so it can update itself. The AppImage is built on Ubuntu 24.04, so the system needs a glibc at least as
  new as that release's.

Every release also carries `release.json` and `release.json.minisig`. The manifest lists the name, size and SHA-256 of
each installer and update package, and the signature is a Minisign signature made with the Basalt Desktop release key
(Ed25519, key ID `7FE0EBE5A2085B34`, public half in [`keys/release.pub`](keys/release.pub)). To check a download, install
[minisign](https://jedisct1.github.io/minisign/), download both files, and run:

```sh
minisign -Vm release.json -P RWQ0Wwii5evgf1N3THGd7DT5vPSBKIazEBx94y0SuP51yM8cDV6PFURI
```

It prints `Signature and comment signature verified`. Then compare the SHA-256 of the installer with its line in
`release.json`. [More detail](docs/updates.md#verify-a-download).

## Updates

A packaged install checks for a newer release 8 seconds after launch and every six hours, downloads it in the
background and installs it when you quit. The app accepts an update only when the manifest signature verifies against
the pinned key and the package matches its manifest size and SHA-256. Otherwise nothing is installed and Settings,
About shows "Check failed" with the reason. About also has a manual check, a restart button and an Auto-download
switch. [Update and recovery instructions](docs/updates.md) cover busy machines, SSH Managers and manual installs.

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

Basalt is a free, open source hobby project under the MIT license. Issues and pull requests are welcome; I get to them
when I can.
