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
xcrun vtool -show-build "$app/OKXNative"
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
name=OKX-Native-2.0.0-alpha-iOS-unsigned.ipa
(cd "$stage" && zip -q -r "$name" Payload)
mv "$stage/$name" "$out/"
cd "$out"
unzip -t "$name"
shasum -a 256 "$name" >"$name.sha256"
