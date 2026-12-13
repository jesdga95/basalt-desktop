#!/bin/sh
# Builds the Linux half of a release into OUT_DIR and signs it: the static Manager, the app's AppImage and deb,
# release.json and release.json.minisig, then verifies the signature against keys/release.pub.
# Usage: scripts/release-local.sh KEY_FILE OUT_DIR [VERSION]
# Needs musl-gcc, or CC_x86_64_unknown_linux_musl set to a C compiler, and the x86_64-unknown-linux-musl rust target.
set -eu

if [ $# -lt 2 ]; then
    echo "usage: $0 KEY_FILE OUT_DIR [VERSION]" >&2
    exit 2
fi
key=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
root=$(cd "$(dirname "$0")/.." && pwd)
version=${3:-$(sed -n 's/.*"version": "\(.*\)",/\1/p' "$root/app/package.json" | head -1)}
: "${CC_x86_64_unknown_linux_musl:=musl-gcc}"
export CC_x86_64_unknown_linux_musl

rm -rf "$out/files"
mkdir -p "$out/files"

cd "$root"
cargo build --release --target x86_64-unknown-linux-musl -p basalt-manager -p basalt-sign
cp target/x86_64-unknown-linux-musl/release/basalt-manager "$out/files/basalt-manager-linux-x64"

(cd app && npm ci && npm run dist:linux)
cp app/release/*.AppImage app/release/*.deb "$out/files/"

# basalt-sign was built for musl above, which runs on this host too.
sign=target/x86_64-unknown-linux-musl/release/basalt-sign
"$sign" manifest "$out/files" --version "$version" \
    --base-url "https://github.com/jesdga95/basalt-desktop/releases/download/v$version" --out "$out/release.json"
"$sign" sign "$out/release.json" --key "$key"
"$sign" verify "$out/release.json" --public keys/release.pub
