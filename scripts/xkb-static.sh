#!/usr/bin/env bash
# Builds libxkbcommon (with its X11 part) and libxcb-xkb as static, position-independent archives for the Linux
# desktop, so the app needs neither libxkbcommon-x11-0 nor libxcb-xkb1, which a stock desktop install lacks.
# libxkbcommon-x11 fills libxkbcommon's private structures directly, so both come from one source release and link
# into one archive. Point BASALT_XKB_STATIC at the output folder when building the desktop (desktop/build.rs).
#
# Usage: scripts/xkb-static.sh OUT_DIR
# Needs: curl, sha256sum, tar, xz, python3, meson >= 1.4, ninja, bison, cc, ar, and the libxcb1-dev headers.
set -euo pipefail

XKBCOMMON=1.13.3
XKBCOMMON_SHA256=b50339154ec5351fe985cfa874cd3367e1e656b2688a1f23f3ed856fbb94d6f2
XCB=1.17.0
XCB_SHA256=599ebf9996710fea71622e6e184f3a8ad5b43d0e5fa8c4e407123c88a59a6d55
XCB_PROTO=1.17.0
XCB_PROTO_SHA256=2c1bacd2110f4799f74de6ebb714b94cf6f80fb112316b1219480fd22562148c

out=$(mkdir -p "$1" && cd "$1" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fetch() { # url sha256 file
    curl -sSLf --retry 3 -o "$work/$3" "$1"
    echo "$2  $work/$3" | sha256sum -c --quiet -
    tar -xf "$work/$3" -C "$work"
}
fetch "https://github.com/xkbcommon/libxkbcommon/archive/refs/tags/xkbcommon-$XKBCOMMON.tar.gz" \
    "$XKBCOMMON_SHA256" xkbcommon.tar.gz
fetch "https://xorg.freedesktop.org/archive/individual/lib/libxcb-$XCB.tar.xz" "$XCB_SHA256" xcb.tar.xz
fetch "https://xorg.freedesktop.org/archive/individual/proto/xcb-proto-$XCB_PROTO.tar.xz" "$XCB_PROTO_SHA256" \
    xcb-proto.tar.xz

cflags="-O2 -fPIC -fstack-protector-strong -D_FORTIFY_SOURCE=2"

# libxcb-xkb: generate the XKB protocol bindings and compile them. libxcb itself stays the system's shared library.
xcb="$work/libxcb-$XCB/src"
gen="$work/xcb-gen"
mkdir -p "$gen/include/xcb" "$gen/pkgconfig"
(cd "$gen" && for proto in xproto xkb; do
    python3 -I "$xcb/c_client.py" -c "libxcb $XCB" -l "" -s 3 -p "$work/xcb-proto-$XCB_PROTO" \
        "$work/xcb-proto-$XCB_PROTO/src/$proto.xml"
done)
: > "$gen/config.h"
cp "$xcb/xcb.h" "$xcb/xcbext.h" "$gen/xproto.h" "$gen/xkb.h" "$gen/include/xcb/"
cc $cflags -I "$gen" -I "$xcb" -c "$gen/xkb.c" -o "$gen/xkb.o"
rm -f "$out/libxcb-xkb.a"
ar rcs "$out/libxcb-xkb.a" "$gen/xkb.o"
cat > "$gen/pkgconfig/xcb-xkb.pc" <<EOF
Name: XCB XKB
Description: XCB Keyboard Extension (static, generated)
Version: $XCB
Requires: xcb
Libs: $out/libxcb-xkb.a
Cflags: -I$gen/include
EOF

# libxkbcommon with the X11 part, paths as distributions configure them (/usr/share/X11/xkb, /etc/xkb).
src="$work/libxkbcommon-xkbcommon-$XKBCOMMON"
CFLAGS="$cflags" PKG_CONFIG_PATH="$gen/pkgconfig${PKG_CONFIG_PATH:+:$PKG_CONFIG_PATH}" meson setup "$work/build" "$src" \
    --prefix=/usr --buildtype=release -Ddefault_library=static -Db_staticpic=true \
    -Dxkb-config-root=/usr/share/X11/xkb -Dx-locale-root=/usr/share/X11/locale \
    -Denable-x11=true -Denable-wayland=false -Denable-xkbregistry=false -Denable-tools=false -Denable-docs=false \
    -Denable-bash-completion=false >/dev/null
ninja -C "$work/build" libxkbcommon.a libxkbcommon-x11.a >/dev/null

# One archive: libxkbcommon plus the X11-only objects (the X11 library repeats some of libxkbcommon's own sources).
merge="$work/merge"
mkdir -p "$merge"
(cd "$merge" && ar x "$work/build/libxkbcommon.a")
for name in $(ar t "$work/build/libxkbcommon-x11.a" | grep '^src_x11_'); do
    (cd "$merge" && ar x "$work/build/libxkbcommon-x11.a" "$name")
done
rm -f "$out/libxkbcommon.a"
ar rcs "$out/libxkbcommon.a" "$merge"/*.o
echo "xkbcommon $XKBCOMMON, xcb-xkb $XCB" > "$out/VERSION"
