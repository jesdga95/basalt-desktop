#!/usr/bin/env bash
# Runs what CI runs before a commit: format, lint and tests for the Manager and the app.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cd app
npm run lint
npm test
