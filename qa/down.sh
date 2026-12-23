#!/usr/bin/env bash
# Stops one copy of the app and removes its data. `--all` stops all copies.
set -euo pipefail

base=${ROWBOOK_QA_DIR:-${XDG_RUNTIME_DIR:-/tmp}/rowbook-qa}
if [[ ${1:?usage: qa/down.sh <name> | --all} == --all ]]; then
  for directory in "$base"/*/; do [[ -d $directory ]] && "$0" "$(basename "$directory")"; done
  exit 0
fi
[[ $1 =~ ^[a-z0-9-]+$ ]] || { echo "The name can have only a-z, 0-9, and -." >&2; exit 1; }
for program in app weston; do
  file=$base/$1/$program.pid
  # The process id can belong to another program after a restart, so examine the name first.
  if [[ -f $file ]] && grep -qE '^(rowbook|weston)$' "/proc/$(<"$file")/comm" 2>/dev/null; then
    kill "$(<"$file")" || true
  fi
done
find "$base/$1" -depth -delete 2>/dev/null || true
