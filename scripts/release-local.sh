#!/bin/sh
# Package the native Linux desktop with the staged cross-platform Manager builds.
set -eu
out=${1:?usage: scripts/release-local.sh OUT_DIR}
mkdir -p "$out/files"
out=$(realpath "$out")
cd "$(dirname "$0")/.."
cargo xtask dist
cp target/dist/Basalt-linux-*.tar.gz "$out/files/"
