#!/bin/sh
# A throwaway SSH box for the SSH install smoke: sshd as the current user on 127.0.0.1:<port>, key login only, with its
# own HOME under <dir>, and stand-ins for `systemctl --user` and `loginctl` so the host user's service manager and
# linger are never touched. Prints the env for plan-ssh.cjs. Stop it with: kill "$(cat <dir>/sshd.pid)".
# The installed Manager listens on MANAGER_PORT (default 7443; set it when something else on this machine holds 7443).
# Usage: ssh-testbox.sh <dir> [port]
set -eu
dir=$(mkdir -p "$1" && cd "$1" && pwd)
port=${2:-22722}
mkdir -p "$dir/home" "$dir/bin"
if [ -n "${MANAGER_PORT:-}" ]; then
  mkdir -p "$dir/home/.local/share/basalt-manager"
  echo "{\"port\": $MANAGER_PORT}" > "$dir/home/.local/share/basalt-manager/manager.json"
fi
[ -f "$dir/host_key" ] || ssh-keygen -q -t ed25519 -N "" -f "$dir/host_key"
[ -f "$dir/client_key" ] || ssh-keygen -q -t ed25519 -N "" -f "$dir/client_key"
cp "$dir/client_key.pub" "$dir/authorized_keys"
chmod 600 "$dir/authorized_keys"
cat > "$dir/sshd_config" <<CONF
ListenAddress 127.0.0.1
Port $port
HostKey $dir/host_key
PidFile $dir/sshd.pid
AuthorizedKeysFile $dir/authorized_keys
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
AllowUsers $(id -un)
SetEnv HOME=$dir/home PATH=$dir/bin:/usr/local/bin:/usr/bin:/bin
Subsystem sftp internal-sftp
X11Forwarding no
AllowTcpForwarding local
PermitOpen 127.0.0.1:*
CONF
cat > "$dir/bin/systemctl" <<'SH'
#!/bin/sh
# `restart basalt-manager` runs the installed Manager detached; everything else succeeds quietly.
pidf="$HOME/basalt-manager.pid"
case " $* " in
  *" restart basalt-manager "*)
    [ -f "$pidf" ] && kill "$(cat "$pidf")" 2>/dev/null
    setsid "$HOME/.local/share/basalt-manager/bin/basalt-manager" serve >"$HOME/basalt-manager.log" 2>&1 </dev/null &
    echo $! >"$pidf"
    ;;
esac
exit 0
SH
cat > "$dir/bin/loginctl" <<'SH'
#!/bin/sh
echo "loginctl: not available on this test box" >&2
exit 1
SH
chmod +x "$dir/bin/systemctl" "$dir/bin/loginctl"
"$(command -v sshd || echo /usr/sbin/sshd)" -f "$dir/sshd_config" -E "$dir/sshd.log"
echo "E2E_SSH_TARGET='$(id -un)@127.0.0.1'"
echo "E2E_SSH_ARGS='-p $port -i $dir/client_key -o UserKnownHostsFile=$dir/known_hosts -o StrictHostKeyChecking=accept-new'"
