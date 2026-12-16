#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "[ERROR] iOS builds require macOS and Xcode."
  exit 1
fi

if ! command -v xcodebuild >/dev/null 2>&1; then
  echo "[ERROR] xcodebuild not found. Install Xcode and its command-line tools first."
  exit 1
fi

echo "[1/3] Building frontend..."
pnpm --dir "$ROOT_DIR/frontend" run build

echo "[2/3] Syncing Capacitor iOS project..."
pnpm --dir "$ROOT_DIR/frontend" exec cap sync ios

echo "[3/3] Building iOS Simulator app..."
xcodebuild \
  -project "$ROOT_DIR/frontend/ios/App/App.xcodeproj" \
  -scheme App \
  -configuration Debug \
  -destination 'generic/platform=iOS Simulator' \
  -derivedDataPath "$ROOT_DIR/frontend/ios/DerivedData" \
  CODE_SIGNING_ALLOWED=NO \
  build

echo "[OK] iOS Simulator build complete."
echo "App: $ROOT_DIR/frontend/ios/DerivedData/Build/Products/Debug-iphonesimulator/App.app"
