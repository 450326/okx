#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
rustup target add aarch64-apple-ios-sim
bash ios/build.sh simulator
mkdir -p output/previews
for kind in 'Pro Max' 'Duo'; do
  id=$(xcrun simctl list devices available -j | jq -r --arg kind "$kind" '
    [.devices | to_entries[] | .value[] | select(.name | startswith("iPhone") and endswith($kind))] | sort_by(.name) | last.udid // empty')
  if [[ -z "$id" ]]; then echo "No $kind simulator available" >&2; exit 1; fi
  test -n "$id"
  xcrun simctl bootstatus "$id" -b
  xcrun simctl list devices | grep -F "$id"
  for attempt in {1..8}; do
    if xcrun simctl install "$id" output/iphonesimulator/OKXNative.app; then break; fi
    sleep 5
  done
  launch=$(xcrun simctl launch --stdout=/tmp/okx.stdout --stderr=/tmp/okx.stderr "$id" com.okx.trading.nativeapp)
  echo "$launch"
  pid=${launch##*: }
  sleep 12
  if [[ "$kind" == Duo ]]; then
    for display in 3 1; do
      xcrun simctl io "$id" screenshot --display="$display" "output/previews/Duo-$display.png" || true
    done
    # simctl may return a completely black frame for the inactive display.
    # At least one display must have a visible app before the test passes.
    xcrun swift ios/verify-preview.swift output/previews/Duo-*.png
  else
    xcrun simctl io "$id" screenshot output/previews/Pro-Max.png
  fi
  if ! ps -p "$pid" -o comm= | grep -q 'OKXNative'; then
    tail -n 50 /tmp/okx.stderr || true
    echo "App exited before launch verification"
    exit 1
  fi
  xcrun simctl shutdown "$id"
done
