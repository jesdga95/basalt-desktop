#!/bin/sh
# Builds the Linux half of a release into OUT_DIR: the static agent and Manager (laid out where the installer takes
# them from, for Linux only), then the app's AppImage and deb.
# Usage: scripts/release-local.sh OUT_DIR
# Needs musl-gcc, or CC_x86_64_unknown_linux_musl set to a C compiler, and the x86_64-unknown-linux-musl rust target.
set -eu

if [ $# -lt 1 ]; then
    echo "usage: $0 OUT_DIR" >&2
    exit 2
fi
mkdir -p "$1"
out=$(realpath "$1")
root=$(cd "$(dirname "$0")/.." && pwd)
: "${CC_x86_64_unknown_linux_musl:=musl-gcc}"
export CC_x86_64_unknown_linux_musl

rm -rf "$out/files"
mkdir -p "$out/files"

cd "$root"
cargo build --release --target x86_64-unknown-linux-musl -p basalt-agent -p basalt-manager
mkdir -p app/resources/bin/linux-x64
cp target/x86_64-unknown-linux-musl/release/basalt-agent target/x86_64-unknown-linux-musl/release/basalt-manager app/resources/bin/linux-x64/

(cd app && npm ci && npm run dist:linux)
cp app/release/*.AppImage app/release/*.deb "$out/files/"
