# Contributing to Basalt Desktop

Basalt Desktop is the app (Rust, GPUI) and Basalt Manager (Rust) that install, configure and run the
[Basalt](https://github.com/jesdga95/basalt) engine on a GPU machine, locally or remotely.

## Code structure

The workspace contains the GPUI desktop in `desktop/`, the local Agent in `agent/`, the Manager
in `manager/` and shared Rust code in `common/`. Build and packaging commands live in `xtask/`.
Use [the build guide](docs/building.md) to stage helper binaries before checking the desktop.

- **The engine does the inference, the Manager manages it.** Anything about inference stays in `basalt serve`. The Manager
  installs, fetches, writes the config, supervises and pairs; the app shows and asks.
- **One path.** Local mode is remote mode over loopback: the app always talks to a Manager through the same API.
- **One engine adapter.** What the Manager learns from the engine (releases, doctor, config checks, the model list) goes
  through `manager/src/engine/source.rs`, so a change in Basalt changes one file.
- **Logic exists once.** Follow the existing pattern before adding a new one.

## Rules

- **No shims.** A renamed or removed setting, route, flag or field is simply gone; every reader changes in the same
  commit. No `new || old`, no alias, no stub that names the replacement.
- **No dead code** and no experimental switches. A feature is on, or it is not in the tree.
- **No fallbacks that hide a failure.** A missing piece is reported with its fix; it is not papered over.
- **Files stay under 1,000 lines.** Split by responsibility before that.
- **Nothing public by default.** The Manager binds loopback unless the user turns on LAN, and then only private
  addresses. The engine never listens beyond 127.0.0.1.
- **Every download is verified** (sha256 against the source's hash, release manifests against the pinned key).

## Code style

- Comments are brief and stateless: what the code does and why. No measured numbers, dates or history in comments.
- UI text uses proper casing ("Basalt") and no em dashes. No status dots, pills or filled buttons: see the console's
  style (state is a word with colour and weight).

## What every change must include

- Cover changed logic with Rust tests. Run `cargo test --locked --workspace` and `cargo xtask integration`.
- Run `cargo fmt --all --check` and `cargo clippy --locked --workspace --all-targets -- -D warnings`.
- `scripts/check.sh` runs all of these, as CI does. Install it as a pre-commit hook so a red commit never lands:
  `ln -s ../../scripts/check.sh .git/hooks/pre-commit`.

## Commits and pull requests

- Small, logical commits with the message style `area: what it does`. Each commit must build.
- No personal names or machine configurations in commit messages, comments or docs.
- No notes, scratch files or generated reports in the repo. Never commit a private key.
- Docs: no file over 300 lines; keep docs short, stateless and free of duplication.

## License

By contributing you agree that your contributions are licensed under the MIT license.

For UI migrations, follow the [screen-by-screen visual review](docs/visual-parity.md).
