#!/usr/bin/env bash
# Exercise the real installer on a disposable, older package without touching an installed copy.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
vpk pack --skip-updates --yes -u BasaltDesktop --packTitle Basalt -c macos-arm64 -v 0.0.1 \
    --delta None -o "$work/old" -p target/desktop/Basalt.app -e Basalt --signAppIdentity=-
ditto -xk "$work/old/"*-Portable.zip "$work/install"
app="$work/install/Basalt.app"
metadata="$app/Contents/Resources/sq.version"
grep -q '<version>0.0.1</version>' "$metadata"
mkdir -p "$work/home"
package=("$PWD"/target/release-assets/*-macos-arm64-full.nupkg)
test "${#package[@]}" = 1
HOME="$work/home" "$app/Contents/MacOS/UpdateMac" apply --package "${package[0]}" --silent --norestart
version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' target/desktop/Basalt.app/Contents/Info.plist)
grep -Fq "<version>$version</version>" "$metadata"
test -x "$app/Contents/MacOS/Basalt"
test -x "$app/Contents/MacOS/UpdateMac"
codesign --verify --deep --strict "$app"
