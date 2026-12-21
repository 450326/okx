#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(node -p "require('./package.json').version")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
case "$(uname -sm)" in
  'Linux x86_64') arch=x64; deb=amd64; rpm=x86_64
    hash=e18f625c59096773a08eabc889e41a9b44a265478ca3ad36441b66f8216dde17 ;;
  'Linux aarch64') arch=arm64; deb=arm64; rpm=aarch64
    hash=1d72b6c0f94bed300f455af7a57c373b1b899cf6768c51176b336a200db5de31 ;;
  *) echo 'Linux x86_64 or aarch64 required' >&2; exit 1 ;;
esac
out="$PWD/release/linux-$arch"
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root="$work/root"
app="$root/opt/okx-trading"
mkdir -p "$app" "$root/usr/bin"
pkg-config --atleast-version=2.40 webkit2gtk-4.1
cc -std=c11 -O2 -Wall -Werror=implicit-function-declaration $(pkg-config --cflags webkit2gtk-4.1) \
  -c linux/view.c -o "$work/view.o"
# Keep the GTK object before libc so AArch64 can resolve its stack guard.
ar rcs "$work/libokxview.a" "$work/view.o"
rustc --edition 2021 -C opt-level=s -C strip=symbols -C panic=abort \
  -L "native=$work" -l static=okxview -C link-args="$(pkg-config --libs webkit2gtk-4.1)" \
  linux/main.rs -o "$app/okx-trading"
node -e 'require("./scripts/prepare-runtime")(process.argv[1])' "$app"
runtime=node-v24.24.0-linux-$arch
curl -fsSL --proto '=https' --retry 3 "https://nodejs.org/dist/v24.24.0/$runtime.tar.xz" -o "$work/node.tar.xz"
echo "$hash  $work/node.tar.xz" | sha256sum --check
tar -xJf "$work/node.tar.xz" -C "$work" "$runtime/bin/node" "$runtime/LICENSE"
install -m755 "$work/$runtime/bin/node" "$app/node"
install -m644 "$work/$runtime/LICENSE" "$app/NODE-LICENSE.txt"
install -m644 linux/okx-trading.svg "$app/"
install -Dm644 linux/okx-trading.svg "$root/usr/share/icons/hicolor/scalable/apps/okx-trading.svg"
install -Dm644 linux/okx-trading.desktop "$root/usr/share/applications/okx-trading.desktop"
ln -s /opt/okx-trading/okx-trading "$root/usr/bin/okx-trading"
desktop-file-validate "$root/usr/share/applications/okx-trading.desktop"
"$app/node" -e 'require("node:sqlite")'
if [[ "$#" == 1 && "$1" == --test ]]; then
  bash linux/test.sh "$app/okx-trading"
fi

base="OKX-Trading-$version-Linux-$arch"
mkdir -p "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: okx-trading
Version: $version-1
Architecture: $deb
Maintainer: OKX Trading <450326@users.noreply.github.com>
Section: utils
Priority: optional
Depends: libc6 (>= 2.35), libstdc++6, libgtk-3-0 | libgtk-3-0t64, libwebkit2gtk-4.1-0 (>= 2.40)
Description: OKX Trading desktop with local trading simulator
 Rust and WebKitGTK desktop with bundled Node.js and SQLite backend.
EOF
dpkg-deb --build --root-owner-group -Zxz -z6 "$root" "$out/$base.deb"
rpmbuild -bb --target "$rpm" --define "_topdir $work/rpmbuild" --define "app_version $version" \
  --define "source_root $root" linux/okx-trading.spec
cp "$work/rpmbuild/RPMS/$rpm/okx-trading-$version-1.$rpm.rpm" "$out/$base.rpm"
XZ_OPT="-T2 -6" tar --owner=0 --group=0 -cJf "$out/$base.tar.xz" -C "$root/opt" okx-trading
cd "$out"
test "$(dpkg-deb -f "$base.deb" Architecture)" = "$deb"
test "$(rpm -qp --qf '%{ARCH}' "$base.rpm")" = "$rpm"
rpm -K "$base.rpm"
mkdir "$work/deb" "$work/rpm" "$work/portable"
dpkg-deb -x "$base.deb" "$work/deb"
(rpm2cpio "$base.rpm" | (cd "$work/rpm" && cpio -idm --quiet))
tar -xf "$base.tar.xz" -C "$work/portable"
for unpacked in "$work/deb/opt" "$work/rpm/opt" "$work/portable"; do
  diff -qr "$app" "$unpacked/okx-trading"
  test -x "$unpacked/okx-trading/okx-trading"
  test -x "$unpacked/okx-trading/node"
done
sha256sum "$base.deb" "$base.rpm" "$base.tar.xz" | tee "$base.sha256"
du -h "$base".*
