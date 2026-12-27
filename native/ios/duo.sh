#!/usr/bin/env bash
# Called by smoke.sh after a single launch. The simulator process must survive both cycles.
set -euo pipefail
export HINGE_DEVICE="$1"
pid="$2"
probe="$3"
out=output/previews
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
xcrun swiftc ios/verify-preview.swift -o "$work/visible"
alive() { ps -p "$pid" -o comm= | grep -q OKXNative; }
frame() { jq -r '.serial // 0' "$probe/frame.json" 2>/dev/null || echo 0; }
capture() {
  local name="$1" pose="$2" page="$3" previous attempt
  local stem="$out/Duo-$name"
  alive
  if [[ "$pose" != keep ]]; then
    # Hinge validates the requested angle; --wait also checks the active display.
    hinge -t 20 --wait "$pose"
  fi
  previous=$(frame)
  for attempt in {1..8}; do
    sleep 2
    alive
    if ! hinge --json posture >"$work/pose.json"; then continue; fi
    if ! cp "$probe/frame.json" "$work/ui.json"; then continue; fi
    if ! jq -e --argjson previous "$previous" --argjson page "$page" \
      '.serial > $previous and .page == $page and .local and .searchPreserved and .edgeBack and
      ($page == 0 or (.draftPreserved and .chart))' "$work/ui.json" >/dev/null; then
      cat "$work/ui.json"
      continue
    fi
    if ! hinge --json screenshot "$stem.png" >"$work/shot.json"; then continue; fi
    if ! "$work/visible" "$stem.png"; then continue; fi
    jq -n --slurpfile pose "$work/pose.json" --slurpfile ui "$work/ui.json" --slurpfile shot "$work/shot.json" \
      '{angle:$pose[0].angle,display:$shot[0].display,active:$pose[0].activeDisplay,
        displays:$pose[0].displays,ui:$ui[0]}' > "$stem.json"
    cat "$stem.json"
    return 0
  done
  echo "No fresh, visible frame for $name" >&2
  return 1
}

capture 01-market-cover close 0
capture 02-market-inner open 0
capture 03-market-refold close 0
# Change pages only here. Never re-enter a value after a fold.
touch "$probe/trade"
capture 04-trade-cover keep 1
capture 05-trade-inner open 1
capture 06-trade-half half 1
capture 07-trade-refold close 1
alive
python3 ios/verify-duo.py "$out" "$pid"
