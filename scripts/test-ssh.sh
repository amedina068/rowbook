#!/usr/bin/env bash
# Starts a private SSH server on this computer and runs the tunnel test through it.
# It does not read or change the SSH files of the user.
set -euo pipefail
cd "$(dirname "$0")/.."

directory=$(mktemp -d)
server=""
clean() {
    if [ -n "$server" ]; then kill "$server" 2>/dev/null || true; fi
    rm -r "$directory"
}
trap clean EXIT
port=${TABLERO_TEST_SSH_PORT:-52222}

ssh-keygen -q -t ed25519 -N '' -f "$directory/host"
ssh-keygen -q -t ed25519 -N '' -f "$directory/user"
cp "$directory/user.pub" "$directory/authorized"
echo "[127.0.0.1]:$port $(cut -d' ' -f1,2 "$directory/host.pub")" >"$directory/known"

cat >"$directory/server.conf" <<CONF
Port $port
ListenAddress 127.0.0.1
HostKey $directory/host
AuthorizedKeysFile $directory/authorized
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
PidFile none
CONF
cat >"$directory/client.conf" <<CONF
Host tablero-test
    HostName 127.0.0.1
    Port $port
    IdentityFile $directory/user
    IdentitiesOnly yes
    UserKnownHostsFile $directory/known
CONF

# The app runs `ssh` from PATH. This one uses the private configuration.
real=$(command -v ssh)
mkdir "$directory/bin"
printf '#!/bin/sh\nexec %s -F %s "$@"\n' "$real" "$directory/client.conf" >"$directory/bin/ssh"
chmod +x "$directory/bin/ssh"

"$(command -v sshd || echo /usr/sbin/sshd)" -D -e -f "$directory/server.conf" 2>"$directory/log" &
server=$!
sleep 1
kill -0 "$server" 2>/dev/null || { cat "$directory/log" >&2; exit 1; }

TABLERO_TEST_SSH=tablero-test PATH="$directory/bin:$PATH" \
    cargo test -p tablero-core --test drivers ssh_tunnel -- --nocapture
