#!/usr/bin/env bash
set -euo pipefail
binary=$(realpath "$1")
work=$(mktemp -d)
holder=
cleanup() {
  if [[ -n $holder ]]; then kill "$holder" 2>/dev/null || true; wait "$holder" || true; fi
  rm -rf -- "$work"
}
trap cleanup EXIT
export HOME="$work" XDG_DATA_HOME="$work/share" XDG_CACHE_HOME="$work/cache" TMPDIR="$work"
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1
test_app() {
  timeout 75s dbus-run-session -- xvfb-run -a -s '-screen 0 1440x960x24' "$binary" "$1"
}
test_app --smoke-test
# Check the service has actually stopped, then hold the port with a different process.
python3 -u - "$work/ready" <<'PY' &
import socket, sys, time
from pathlib import Path
with socket.create_server(('127.0.0.1', 3000)) as server:
    Path(sys.argv[1]).touch()
    time.sleep(90)
PY
holder=$!
for i in {1..50}; do
  if [[ -e "$work/ready" ]]; then break; fi
  sleep 0.1
done
test -e "$work/ready"
test_app --smoke-conflict
kill -0 "$holder"
echo 'Login, service health, pause/start/restart, closing and port conflict tests passed.'
