#!/usr/bin/env bash
# Starts one isolated copy of the app in a headless compositor. Prints its facts as JSON.
# Usage: qa/up.sh <name> [settings folder to copy]
set -euo pipefail

name=${1:?usage: qa/up.sh <name>}
[[ $name =~ ^[a-z0-9-]+$ ]] || { echo "The name can have only a-z, 0-9, and -." >&2; exit 1; }
repo=$(cd "$(dirname "$0")/.." && pwd)
root=${ROWBOOK_QA_DIR:-${XDG_RUNTIME_DIR:-/tmp}/rowbook-qa}/$name
weston=${WESTON:-weston}
size=${SIZE:-1200x780}
[[ -e $root ]] && { echo "$root exists. Run qa/down.sh $name first." >&2; exit 1; }
mkdir -p "$root/config" "$root/run"
chmod 700 "$root/run"
[[ -n ${2:-} ]] && cp -r "$2/." "$root/config/"
python3 -I "$repo/qa/demo.py" "$root/shop.db"

env -u DISPLAY -u WAYLAND_DISPLAY XDG_RUNTIME_DIR="$root/run" "$weston" \
  --backend=headless --renderer=gl --shell=kiosk-shell.so --width="${size%x*}" --height="${size#*x}" \
  --socket=wl --no-config --idle-time=0 --fake-seat --debug >"$root/weston.log" 2>&1 &
echo $! >"$root/weston.pid"
for _ in $(seq 50); do [[ -S $root/run/wl ]] && break; sleep 0.1; done

# The bus address is invalid on purpose: the app must not touch the keychain of the user.
env -u DISPLAY XDG_RUNTIME_DIR="$root/run" WAYLAND_DISPLAY=wl \
  DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent ROWBOOK_CONFIG_DIR="$root/config" \
  GPUI_KIT_DRIVER="socket:$root/run/app" GPUI_KIT_DRIVER_SIZE="$size" \
  "${ROWBOOK_BIN:-$repo/target/debug/rowbook}" >"$root/app.log" 2>&1 &
echo $! >"$root/app.pid"
for _ in $(seq 100); do [[ -S $root/run/app ]] && break; sleep 0.1; done
[[ -S $root/run/app ]] || { echo "The app did not start. Read $root/app.log." >&2; exit 1; }

printf '{"name":"%s","driver":"%s","socket":"%s","sqlite":"%s","config":"%s","log":"%s"}\n' \
  "$name" "$repo/qa/drive.py" "$root/run/app" "$root/shop.db" "$root/config" "$root/app.log"
