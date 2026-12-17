#!/usr/bin/env bash
# Package only the verified Desktop, never the rest of target/desktop.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(cargo metadata --format-version 1 --locked --no-deps | python3 -c 'import json,sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"]=="basalt-desktop"))')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/app" target/release-assets
case "$(uname -s)-$(uname -m)" in
    Darwin-arm64)
        channel=macos-arm64
        # Velopack adds UpdateMac and sq.version. Ad-hoc sign the complete bundle after insertion.
        args=(-p target/desktop/Basalt.app -e Basalt --signAppIdentity=-)
        ;;
    Linux-x86_64)
        channel=linux-x64
        cp target/desktop/basalt-desktop LICENSE THIRD_PARTY_LICENSES "$work/app/"
        args=(-p "$work/app" -e basalt-desktop -i desktop/assets/app-icon/icon.png -r linux-x64)
        ;;
    MINGW*-x86_64|MSYS*-x86_64)
        channel=windows-x64
        cp target/desktop/basalt-desktop.exe LICENSE THIRD_PARTY_LICENSES "$work/app/"
        args=(-p "$work/app" -e basalt-desktop.exe -i desktop/assets/app-icon/icon.ico -r win-x64)
        ;;
    *) echo 'Unsupported release platform.' >&2; exit 1 ;;
esac
vpk pack --skip-updates --yes -u BasaltDesktop --packTitle Basalt -c "$channel" -v "$version" \
    --delta None -o "$work/vpk" "${args[@]}"
package="BasaltDesktop-$version-$channel-full.nupkg"
test -s "$work/vpk/$package"
case "$channel" in
    macos-arm64)
        ditto -xk "$work/vpk/"*-Portable.zip "$work/check"
        codesign --verify --deep --strict "$work/check/Basalt.app"
        test -x "$work/check/Basalt.app/Contents/MacOS/UpdateMac"
        hdiutil create -quiet -ov -format UDZO -volname Basalt -srcfolder "$work/check/Basalt.app" \
            "target/release-assets/Basalt-$channel.dmg"
        ;;
    linux-x64)
        cp "$work/vpk/"*.AppImage "target/release-assets/Basalt-$channel.AppImage"
        ;;
    windows-x64)
        # Verify that the update itself contains the same Desktop and bundled helpers as the checked build.
        python3 - "$work/vpk/$package" <<'PYTHON'
import hashlib, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as archive:
    binary, = [name for name in archive.namelist() if name.lower().endswith("/basalt-desktop.exe")]
    with archive.open(binary) as actual, open("target/desktop/basalt-desktop.exe", "rb") as built:
        digest = lambda f: hashlib.file_digest(f, "sha256").digest()
        if digest(actual) != digest(built):
            sys.exit("Packaged Windows executable differs from the verified build")
PYTHON
        cp "$work/vpk/"*-Setup.exe "target/release-assets/Basalt-$channel-Setup.exe"
        ;;
esac
cp "$work/vpk/$package" target/release-assets/
