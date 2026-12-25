#!/usr/bin/env bash
# make-dmg.sh APP OUT.dmg: the disk image Basalt is downloaded in. The app is copied in untouched (ditto keeps its
# signature), with a link to Applications and the arrow picture, laid out by dmgbuild: no Finder or AppleScript, so it
# also works on a runner without a GUI session. dmgbuild and its two dependencies are pinned by hash.
set -euo pipefail
[ "$(uname -s)" = Darwin ] || { echo 'A disk image is made on a Mac.' >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
app=$(cd "$1" && pwd)
out=$2
case "$out" in /*) ;; *) out="$PWD/$out" ;; esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 -m venv "$work/venv"
"$work/venv/bin/pip" install --quiet --disable-pip-version-check --require-hashes --only-binary=:all: \
    -r "$root/scripts/dmg-requirements.txt"
rm -f "$out"
"$work/venv/bin/python" -m dmgbuild -s "$root/scripts/dmg-settings.py" -D "app=$app" -D "root=$root" Basalt "$out"
test -s "$out"
