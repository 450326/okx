#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export IPHONEOS_DEPLOYMENT_TARGET=15.0
target=aarch64-apple-ios
sdk=iphoneos
if [[ ${1:-} == simulator ]]; then
  target=aarch64-apple-ios-sim
  sdk=iphonesimulator
fi
# Earlier SDKs force Duo into a letterboxed compatibility window.
require_duo_sdk() {
  if ! awk -F. '$1 > 27 || ($1 == 27 && $2 >= 1) { ok=1 } END { exit !ok }' <<< "$1"; then
    echo "Duo requires iOS SDK 27.1 or newer (got $1)." >&2
    exit 1
  fi
}
require_duo_sdk "$(xcrun --sdk "$sdk" --show-sdk-version)"
export SDKROOT="$(xcrun --sdk "$sdk" --show-sdk-path)"
cargo build --locked --release --target "$target" --bin okx-native
out="$PWD/output/$sdk"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/Payload/OKXNative.app"
mkdir -p "$app" "$out"
cp ios/Info.plist "$app/"
cp "${CARGO_TARGET_DIR:-target}/$target/release/okx-native" "$app/OKXNative"
chmod 755 "$app/OKXNative"
build=$(xcrun vtool -show-build "$app/OKXNative")
echo "$build"
require_duo_sdk "$(awk '$1=="sdk" {print $2}' <<< "$build")"
test "$(awk '$1=="minos" {print $2}' <<< "$build")" = 15.0
python3 - "$app/OKXNative" <<'PY'
import sys
from pathlib import Path
binary = Path(sys.argv[1]).read_bytes()
for face in ("Regular","Bold"):
    if Path(f"ui/fonts/TradeSans-{face}.ttf").read_bytes() not in binary:
        raise SystemExit(f"Missing embedded {face} font")
PY
test "$(xcrun lipo -archs "$app/OKXNative")" = arm64
icon=../frontend/ios/App/App/Assets.xcassets/AppIcon.appiconset/AppIcon-512@2x.png
for scale in 2 3; do
  px=$((60 * scale))
  sips -z "$px" "$px" "$icon" --out "$app/Icon60@${scale}x.png" >/dev/null
done
plutil -lint "$app/Info.plist"
if [[ $sdk == iphonesimulator ]]; then
  plutil -replace CFBundleSupportedPlatforms.0 -string iPhoneSimulator "$app/Info.plist"
  codesign --force --sign - "$app"
  ditto "$app" "$out/OKXNative.app"
  exit
fi
if codesign -d "$app/OKXNative" 2>/dev/null; then
  codesign --remove-signature "$app/OKXNative"
fi
if codesign -d "$app/OKXNative" 2>/dev/null; then exit 1; fi
name=OKX-Native-2.0.0-alpha.3-iOS-unsigned.ipa
(cd "$stage" && zip -q -r "$name" Payload)
mv "$stage/$name" "$out/"
cd "$out"
unzip -t "$name"
shasum -a 256 "$name" >"$name.sha256"
