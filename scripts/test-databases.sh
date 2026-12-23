#!/usr/bin/env bash
# Starts the databases for the driver tests. The ports accept connections only from this machine.
# Usage: eval "$(scripts/test-databases.sh)" && cargo test
set -euo pipefail

docker compose -f "$(dirname "$0")/test-databases.yml" up -d --wait >&2

echo 'export ROWBOOK_TEST_POSTGRES=postgres://postgres:rowbook@127.0.0.1:55432/postgres'
echo 'export ROWBOOK_TEST_MYSQL=mysql://root:rowbook@127.0.0.1:53306/rowbook'
echo 'export ROWBOOK_TEST_MARIADB=mysql://root:rowbook@127.0.0.1:53307/rowbook'
