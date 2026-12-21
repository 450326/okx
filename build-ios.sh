#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
IOS_DIR="$ROOT_DIR/frontend/ios"
DERIVED_DATA="${IOS_DERIVED_DATA:-$IOS_DIR/DerivedData}"
TARGET="${1:-simulator}"

case "$TARGET" in
  simulator|device|iphone|duo|all) ;;
  *) echo "Usage: $0 [simulator|device|iphone|duo|all]" >&2; exit 2 ;;
esac

if [[ "$(uname -s)" != "Darwin" ]] || ! xcrun --find xcodebuild >/dev/null 2>&1; then
  echo "[ERROR] iOS builds require macOS and Xcode." >&2
  exit 1
fi

require_duo_sdk() {
  local version="$1"
  if [[ ! "$version" =~ ^([0-9]+)\.([0-9]+) ]] ||
     (( BASH_REMATCH[1] < 27 || (BASH_REMATCH[1] == 27 && BASH_REMATCH[2] < 1) )); then
    echo "[ERROR] iPhone Duo requires iOS SDK 27.1 or newer, found $version." >&2
    exit 1
  fi
}

if [[ "$TARGET" == duo || "$TARGET" == iphone ]]; then
  require_duo_sdk "$(xcrun --sdk iphoneos --show-sdk-version)"
fi

echo "[1/3] Building frontend..."
pnpm --dir "$ROOT_DIR/frontend" run build

echo "[2/3] Syncing Capacitor iOS project..."
pnpm --dir "$ROOT_DIR/frontend" exec cap sync ios

build_app() {
  xcodebuild -quiet \
    -project "$IOS_DIR/App/App.xcodeproj" \
    -scheme App \
    -configuration "$1" \
    -destination "generic/platform=$2" \
    -derivedDataPath "$DERIVED_DATA" \
    -onlyUsePackageVersionsFromResolvedFile \
    CODE_SIGNING_ALLOWED=NO build
}

if [[ "$TARGET" == iphone || "$TARGET" == device || "$TARGET" == duo || "$TARGET" == all ]]; then
  echo "[3/3] Building unsigned iOS app (SDK $(xcrun --sdk iphoneos --show-sdk-version))..."
  build_app Release iOS
  app="$DERIVED_DATA/Build/Products/Release-iphoneos/App.app"
  filename=App-unsigned.ipa
  if [[ "$TARGET" == duo || "$TARGET" == iphone ]]; then
    sdk=$(xcrun vtool -show-build "$app/App" | awk '$1 == "sdk" { print $2 }')
    require_duo_sdk "$sdk"
    echo "[OK] App linked with iOS SDK $sdk"
    filename=App-Duo-unsigned.ipa
  fi
  if [[ "$TARGET" == iphone ]]; then
    version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Info.plist")
    minimum=$(/usr/libexec/PlistBuddy -c 'Print :MinimumOSVersion' "$app/Info.plist")
    minos=$(xcrun vtool -show-build "$app/App" | awk '$1 == "minos" { print $2 }')
    echo "[iOS] version=$version Info.plist=$minimum Mach-O=$minos SDK=$sdk"
    [[ "$minimum" == 15.0 && "$minos" == 15.0 && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
    xcrun lipo "$app/App" -verify_arch arm64
    test -s "$app/public/index.html"
    test ! -e "$app/embedded.mobileprovision"
    filename="OKX-Trading-$version-iOS-unsigned.ipa"
  fi
  output="$IOS_DIR/App/output"
  mkdir -p "$output"
  staging="$(mktemp -d "$output/ios.XXXXXXXX")"
  trap 'rm -rf "$staging"' EXIT
  ditto --norsrc "$app" "$staging/Payload/App.app"
  ditto -c -k --norsrc --keepParent "$staging/Payload" "$staging/App-unsigned.ipa"
  mv "$staging/App-unsigned.ipa" "$output/$filename"
  if [[ "$TARGET" == iphone ]]; then
    (cd "$output" && shasum -a 256 "$filename" | tee "$filename.sha256")
  fi
  echo "[OK] Signing required before installation: $output/$filename"
fi

if [[ "$TARGET" == simulator || "$TARGET" == all ]]; then
  echo "[3/3] Building iOS Simulator app..."
  build_app Debug 'iOS Simulator'
  echo "[OK] Simulator app: $DERIVED_DATA/Build/Products/Debug-iphonesimulator/App.app"
fi
