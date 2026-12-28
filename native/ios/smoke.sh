#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
rustup target add aarch64-apple-ios-sim
bash ios/build.sh simulator
mkdir -p output/previews
# Build the shared visibility check once, before the simulators compete for resources.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
xcrun swiftc ios/verify-preview.swift -o "$work/visible"
hinge build-helper
for kind in 'Pro Max' 'Duo'; do
  id=$(xcrun simctl list devices available -j | jq -r --arg kind "$kind" '
    [.devices | to_entries[] | .value[] | select(.name | startswith("iPhone") and endswith($kind))] | sort_by(.name) | last.udid // empty')
  if [[ -z "$id" ]]; then echo "No $kind simulator available" >&2; exit 1; fi
  test -n "$id"
  xcrun simctl bootstatus "$id" -b
  echo "Booted $kind ($id)"
  for attempt in {1..8}; do
    if xcrun simctl install "$id" output/iphonesimulator/OKXNative.app; then break; fi
    sleep 5
  done
  if [[ "$kind" == Duo ]]; then
    data=$(xcrun simctl get_app_container "$id" com.okx.trading.nativeapp data)
    probe=$(mktemp -d "$data/tmp/okx-duo.XXXXXX")
    export SIMCTL_CHILD_OKX_DUO_TEST_DIR="$probe"
  fi
  launch=$(xcrun simctl launch --stdout=/tmp/okx.stdout --stderr=/tmp/okx.stderr "$id" com.okx.trading.nativeapp)
  echo "$launch"
  pid=${launch##*: }
  sleep 12
  if [[ "$kind" == Duo ]]; then
    unset SIMCTL_CHILD_OKX_DUO_TEST_DIR
    bash ios/duo.sh "$id" "$pid" "$probe" "$work/visible"
  else
    xcrun simctl io "$id" screenshot output/previews/Pro-Max.png
    "$work/visible" output/previews/Pro-Max.png
  fi
  if ! ps -p "$pid" -o comm= | grep -q 'OKXNative'; then
    tail -n 50 /tmp/okx.stderr || true
    echo "App exited before launch verification"
    exit 1
  fi
  xcrun simctl shutdown "$id"
done
