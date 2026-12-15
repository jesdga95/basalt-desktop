#!/bin/sh
# A box for the smoke, all on 127.0.0.1: a Manager with its own data folder, a stand-in nvidia-smi (one RTX 5090), a
# stand-in engine (tools/fake-engine, BASALT_FAKE_ENGINE) already installed, the CUDA libraries marked fetched and an empty Qwen4 pack in its models folder, so
# the setup only writes the config and starts the engine. Prints the env for the plans; stop it with `kill $(cat <dir>/manager.pid)`.
# With `bare` as the third argument it is a PC with no GPU and no engine, as on a CI runner.
# E2E_BOX_GPU names the stand-in nvidia-smi folder to use instead (fake-gpu for a driver that is too old, fake-gpu-16gb).
# Usage: BASALT_MANAGER_BIN=<manager> BASALT_FAKE_ENGINE=<built tools/fake-engine> box.sh <dir> [port] [bare]
set -eu
here=$(cd "$(dirname "$0")" && pwd)
dir=$(mkdir -p "$1" && cd "$1" && pwd)
port=${2:-18176}
data="$dir/data"
rm -rf "$data"
mkdir -p "$data/engines" "$data/cuda/13.1.0.3" "$data/models"
if [ "${3:-}" != bare ]; then
  mkdir -p "$data/engines/v0.0.0-fake/bin" "$data/engines/v0.0.0-fake/docs/models"
  cp "${BASALT_FAKE_ENGINE:?set BASALT_FAKE_ENGINE to the built tools/fake-engine}" "$data/engines/v0.0.0-fake/bin/basalt"
  cp "$here/fake-engine-docs/models.json" "$data/engines/v0.0.0-fake/docs/models/models.json"
  printf v0.0.0-fake > "$data/engines/active"
  touch "$data/cuda/13.1.0.3/.complete"
  printf fake > "$data/models/Qwen4-35B-A3B-NVFP4.basalt"
fi
if [ "${3:-}" = bare ]; then
  echo "{\"name\": \"server\", \"port\": $port, \"lan\": false, \"engine_port\": $((port + 1))}" > "$data/manager.json"
else
  cat > "$data/manager.json" <<CONF
{"name": "server", "port": $port, "lan": false, "engine_port": $((port + 1)), "engine_wrapper": [],
 "model_dirs": [{"path": "$data/models", "writable": true}], "engine_repo": "jesdga95/basalt"}
CONF
fi
if [ -n "${E2E_BOX_GPU:-}" ]; then export PATH="$here/$E2E_BOX_GPU:$PATH"
elif [ "${3:-}" = bare ]; then export PATH="$here/fake-gpu-none:$PATH"; else export PATH="$here/fake-gpu-5090:$PATH"; fi
"$BASALT_MANAGER_BIN" --data-dir "$data" serve >"$dir/manager.log" 2>&1 &
echo $! > "$dir/manager.pid"
i=0
until "$BASALT_MANAGER_BIN" --data-dir "$data" code >"$dir/code.txt" 2>/dev/null; do
  i=$((i + 1)); [ "$i" -gt 50 ] && { cat "$dir/manager.log" >&2; exit 1; }; sleep 0.2
done
code=$(sed -n 's/^ *\([A-Z0-9]\{3\} [A-Z0-9]\{3\} [A-Z0-9]\{3\}\) *$/\1/p' "$dir/code.txt" | head -1)
echo "E2E_BOX_PORT=$port"
echo "E2E_BOX_CODE='$code'"
