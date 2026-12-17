#!/usr/bin/env bash
# Real TLS, pairing, binary replacement and rollback in an isolated Linux home. No system service or engine.
# Covers: a rejected start rolls back, a failed restore reports both errors, a busy Manager exits 75 and stays,
# a staged binary deleted mid-upgrade (a dropped SSH session) still installs, and a plain upgrade.
set -euo pipefail
cd "$(dirname "$0")/.."
[[ "$(uname)" == Linux ]]
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir "$work/source"
cp -R Cargo.toml Cargo.lock common manager third_party "$work/source/"
sed -i 's/^members = .*/members = ["common", "manager"]/' "$work/source/Cargo.toml"
sed -i 's/^version.workspace = true/version = "0.0.1"/' "$work/source/manager/Cargo.toml"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --offline --manifest-path "$work/source/Cargo.toml" -p basalt-manager
cp "$CARGO_TARGET_DIR/debug/basalt-manager" "$work/old"
cargo build --locked -p basalt-manager
cp "$CARGO_TARGET_DIR/debug/basalt-manager" "$work/candidate"

export HOME="$work" XDG_DATA_HOME="$work/data" XDG_CONFIG_HOME="$work/config"
export PATH="$work:$PATH"
export root="$XDG_DATA_HOME/basalt-manager"
export bin="$root/bin/basalt-manager"
mkdir -p "$root/bin" "$XDG_CONFIG_HOME/systemd/user"
cp "$work/old" "$bin"
echo "ExecStart=$bin serve" > "$XDG_CONFIG_HOME/systemd/user/basalt-manager.service"
cat > "$work/systemctl" <<'SERVICE'
#!/usr/bin/env bash
set -eu
[[ $1 == --user && $3 == basalt-manager.service ]]
case $2 in
    start)
        [[ ! -e "$HOME/reject-all" ]] || exit 1
        if [[ -e "$HOME/reject" ]] && cmp -s "$bin" "$HOME/candidate"; then
            mv "$HOME/reject" "$HOME/rejected"
            exit 1
        fi
        "$bin" serve </dev/null >>"$HOME/service.log" 2>&1 &
        echo $! > "$HOME/pid" ;;
    stop)
        # A dropped SSH session: the installer's shell deletes the staged binary once the service stopped.
        rm -f "$HOME/drop/staged"
        [[ -e "$HOME/pid" ]] || exit 0
        pid=$(cat "$HOME/pid")
        kill "$pid"
        for _ in {1..100}; do
            [[ -e /proc/$pid/exe ]] || break
            sleep .05
        done
        rm "$HOME/pid" ;;
    *) exit 1 ;;
esac
SERVICE
chmod 700 "$work/systemctl"
trap '"$work/systemctl" --user stop basalt-manager.service || true; rm -rf "$work"' EXIT
port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
echo "{\"port\":$port}" > "$root/manager.json"
systemctl --user start basalt-manager.service
for _ in {1..100}; do
    "$bin" pair --direct --name test > "$work/device.json" 2>/dev/null && break
    sleep .1
done
cp "$root/tls/cert.der" "$work/cert.der"
check_pairing() {
    python3 - "$work/device.json" "$port" "$work/cert.der" <<'PY'
import http.client, json, ssl, sys
with open(sys.argv[1]) as f:
    token = json.load(f)["token"]
with open(sys.argv[3], "rb") as f:
    context = ssl.create_default_context(cadata=f.read())
conn = http.client.HTTPSConnection("localhost", int(sys.argv[2]), context=context, timeout=5)
conn.request("GET", "/m/v1/server", headers={"Authorization": "Bearer " + token})
assert conn.getresponse().status == 200
PY
}
check_pairing
touch "$work/reject"
if "$work/candidate" upgrade 0.0.1; then exit 1; fi
test -e "$work/rejected"
cmp "$bin" "$work/old"
check_pairing

# The previous version does not start either: the original error stays in the report.
touch "$work/reject-all"
if "$work/candidate" upgrade 0.0.1 2>"$work/err"; then exit 1; fi
grep -q "Could not start the Manager service. Restoring Manager 0.0.1 failed too: Could not start" "$work/err"
cmp "$bin" "$work/old"
rm "$work/reject-all"
systemctl --user start basalt-manager.service
for _ in {1..100}; do check_pairing 2>/dev/null && break; sleep .1; done
check_pairing

# A reservation held elsewhere means the Manager is in use: exit 75, nothing replaced.
python3 - "$port" "$work/cert.der" "$root/owner.token" <<'PY'
import http.client, ssl, sys
with open(sys.argv[2], "rb") as f:
    context = ssl.create_default_context(cadata=f.read())
token = open(sys.argv[3]).read().strip()
conn = http.client.HTTPSConnection("localhost", int(sys.argv[1]), context=context, timeout=5)
conn.request("POST", "/m/v1/upgrade/reserve", headers={"Authorization": "Bearer " + token})
assert conn.getresponse().status == 200
PY
set +e
"$work/candidate" upgrade 0.0.1 2>"$work/err"
code=$?
set -e
[[ $code == 75 ]]
grep -q "It updates when the engine stops" "$work/err"
cmp "$bin" "$work/old"
check_pairing
systemctl --user stop basalt-manager.service
systemctl --user start basalt-manager.service
for _ in {1..100}; do check_pairing 2>/dev/null && break; sleep .1; done

# The staged binary disappears after the upgrade started: the running process installs itself anyway.
mkdir "$work/drop"
cp "$work/candidate" "$work/drop/staged"
"$work/drop/staged" upgrade 0.0.1
test ! -e "$work/drop/staged"
cmp "$bin" "$work/candidate"
check_pairing
