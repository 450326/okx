#!/usr/bin/env bash
# Called by smoke.sh after a single launch. The simulator process must survive both cycles.
set -euo pipefail
export HINGE_DEVICE="$1"
pid="$2"
probe="$3"
out=output/previews
visible="$4"
alive() { ps -p "$pid" -o comm= | grep -q OKXNative; }
alive
python3 -u ios/verify-duo.py "$out" "$pid" --capture "$probe" "$visible"
alive
