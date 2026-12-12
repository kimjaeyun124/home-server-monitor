#!/bin/sh
set -eu
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
exec "$base/bin/home-server-monitor-web" -assets "$base/web" \
    -port="${HSM_WEB_PORT:-8080}" -origin="${HSM_WEB_ORIGIN:-}" "$@"
