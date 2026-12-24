#!/usr/bin/env bash
# Builds the site and deploys it with the Cloudflare CLI (`cf auth login` first).
# Usage: site/scripts/deploy.sh [--dry-run]
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ ${1:-} != --dry-run && -n $(git status --porcelain -- . ../docs/guide ../CHANGELOG.md) ]]; then
  echo "Commit your changes first. The deploy must match a commit." >&2
  exit 1
fi
npm test
npm run build

# cf does not support Nuxt projects, so it gets a folder that has only the built files.
# The folder is not in /tmp, because /tmp can be a small disk in memory.
cache=${XDG_CACHE_HOME:-$HOME/.cache}
mkdir -p "$cache"
stage=$(mktemp -d "$cache/rowbook-site.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/.output"
cp -r .output/public "$stage/.output/"
cp -r worker wrangler.jsonc "$stage/"
version=$(node -p "require('./package.json').devDependencies.wrangler")
printf '{"name":"rowbook-site","private":true,"type":"module","devDependencies":{"wrangler":"%s"}}\n' \
  "$version" >"$stage/package.json"
commit=$(git rev-parse --short HEAD)
cd "$stage"
npm install --no-audit --no-fund --loglevel=error
cf migrate >/dev/null
cf deploy --message "$commit" "$@"
