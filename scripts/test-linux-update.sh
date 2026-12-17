#!/usr/bin/env bash
# Exercise the AppImage update without a graphical session, FUSE mount or GPU.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/app" "$work/packages"
cp target/desktop/basalt-desktop "$work/app/"
vpk pack --skip-updates --yes -u BasaltDesktop --packTitle Basalt -c linux-x64 -v 0.0.1 \
    --delta None -o "$work/old" -p "$work/app" -e basalt-desktop -i desktop/assets/app-icon/icon.png -r linux-x64
cp "$work/old/"*.AppImage "$work/Basalt.AppImage"
package=("$PWD"/target/release-assets/*-linux-x64-full.nupkg)
test "${#package[@]}" = 1
(
    cd "$work"
    export APPIMAGE="$work/Basalt.AppImage"
    "$APPIMAGE" --appimage-extract
    grep -q '<version>0.0.1</version>' squashfs-root/usr/bin/sq.version
    squashfs-root/usr/bin/UpdateNix apply --package "${package[0]}" --root "$APPIMAGE" \
        --packageDir "$work/packages" --silent --norestart
    test -x "$APPIMAGE"
)
cmp "$work/Basalt.AppImage" target/release-assets/Basalt-linux-x64.AppImage
