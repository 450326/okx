#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
abi=${1:-arm64-v8a}
case "$abi" in
  arm64-v8a|armeabi-v7a|x86_64) ;;
  *) echo "Unknown ABI: $abi" >&2; exit 1;;
esac
out="$PWD/output/android-$abi"
mkdir -p "$out"
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
sdk="${ANDROID_HOME:?Install Android SDK}"
tools="${ANDROID_BUILD_TOOLS:-$sdk/build-tools/36.0.0}"
# cargo-ndk sets ANDROID_PLATFORM to minSdk. Slint's Java helper needs the compile SDK.
export ANDROID_JAR="$sdk/platforms/android-36/android.jar"
export ANDROID_BUILD_TOOLS_VERSION=36.0.0
# rust-skia 0.157 builds against API 26. Keep cargo-ndk and the manifest in sync.
minimum=$(sed -n 's/.*android:minSdkVersion="\([0-9]*\)".*/\1/p' android/AndroidManifest.xml)
test "$minimum" -ge 26
cargo ndk --platform "$minimum" -t "$abi" -o "$stage/lib" build --locked --release --lib
so="$stage/lib/$abi/libokx_native.so"
elf=$(find "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt" -name llvm-readelf -print -quit)
test -x "$elf"
"$elf" --dyn-syms --wide "$so" | grep 'ANativeActivity_onCreate'
"$elf" -d "$so"
if "$elf" -d "$so" | grep -F 'libc++_shared.so'; then
  echo "Missing bundled C++ runtime" >&2
  exit 1
fi
"$tools/aapt2" compile --dir android/res -o "$stage/res.zip"
"$tools/aapt2" link -o "$stage/raw.apk" -I "$sdk/platforms/android-36/android.jar" \
    --manifest android/AndroidManifest.xml "$stage/res.zip"
mkdir -p "$stage/classes"
# Android's stub jar omits LambdaMetafactory.metafactory. Use the JDK's Java 8
# runtime signatures for javac and let D8 desugar the scanner callbacks.
javac --release 8 -encoding UTF-8 -classpath "$ANDROID_JAR" -d "$stage/classes" android/OKXActivity.java
"$tools/d8" --min-api "$minimum" --lib "$ANDROID_JAR" --output "$stage" "$stage"/classes/com/okx/trading/nativeapp/*.class
test -s "$stage/classes.dex"
(cd "$stage" && zip -q -9 -r raw.apk lib classes.dex)
"$tools/zipalign" -P 16 -f 4 "$stage/raw.apk" "$stage/aligned.apk"
if [[ -z ${OKX_ANDROID_KEYSTORE:-} ]]; then
  export OKX_ANDROID_KEYSTORE="$stage/test.jks" OKX_ANDROID_STORE_PASS="$(openssl rand -hex 20)"
  keytool -genkeypair -keystore "$OKX_ANDROID_KEYSTORE" -storepass:env OKX_ANDROID_STORE_PASS \
    -alias test -keyalg RSA -keysize 2048 -validity 365 -dname "CN=OKX Native Test"
fi
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
grep -Fq "android:versionName=\"$version\"" android/AndroidManifest.xml
name="OKX-Native-$version-$abi.apk"
"$tools/apksigner" sign --ks "$OKX_ANDROID_KEYSTORE" --ks-pass env:OKX_ANDROID_STORE_PASS \
    --out "$out/$name" "$stage/aligned.apk"
cd "$out"
"$tools/apksigner" verify --verbose "$name"
"$tools/zipalign" -P 16 -c 4 "$name"
sha256sum "$name" >"$name.sha256"
