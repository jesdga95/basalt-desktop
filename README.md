# Basalt Desktop

Basalt Desktop installs, configures and runs the [Basalt](https://github.com/jesdga95/basalt) engine, either on this
computer or on a GPU box elsewhere. It has two parts:

- **The app** (`app/`, Electron and TypeScript) for macOS, Windows and Linux. Its pages are first run, models, engine,
  chat, Salty, settings and machines.
- **The Manager** (`manager/`, Rust) is one small binary on each GPU machine, for Linux and Windows. It reads the
  hardware, downloads engine releases and model packs, writes `basalt_config.json` (with a diff and rollback), runs the
  engine and relays its live state. It answers only paired devices, over HTTPS with a pinned certificate.

Ways to reach a machine:

- **This PC:** the app starts a Manager here and pairs with it.
- **LAN:** run `basalt-manager pair` on the box and type its one-time code. The code goes through SPAKE2, and the
  certificate is pinned.
- **SSH:** the app installs the Manager with your own ssh, pairs inside the session, and tunnels the connection.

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

`plan-live.cjs` needs a GPU. It installs and starts the recommended setup, then chats, asks Salty and stops the engine.

## Docs

- [Protocol](docs/protocol.md): the Manager's routes and stream.
- [Pairing](docs/pairing.md)
- [Building and releasing](docs/building.md)
- [Contributing](CONTRIBUTING.md)

MIT licensed.
