#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
rustup target add aarch64-apple-ios-sim
bash ios/build.sh simulator
mkdir -p output/previews
for kind in 'Pro Max' 'Duo'; do
  id=$(xcrun simctl list devices available -j | jq -r --arg kind "$kind" '
    [.devices | to_entries[] | .value[] | select(.name | startswith("iPhone") and endswith($kind))] | sort_by(.name) | last.udid // empty')
  if [[ -z "$id" && "$kind" == Duo ]]; then echo "Duo runtime unavailable"; continue; fi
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
    test -s output/previews/Duo-3.png || test -s output/previews/Duo-1.png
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
