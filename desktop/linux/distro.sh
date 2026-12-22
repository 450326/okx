#!/usr/bin/env bash
# Run in a fresh Debian, Fedora or Arch Linux container with the release directory mounted read-only.
set -euo pipefail
[[ -f /.dockerenv && $1 =~ ^OKX-Trading-[0-9.]+-Linux-(x64|arm64)$ ]]
cd /packages
if [[ -f /etc/arch-release ]]; then
  pacman -Syu --noconfirm --needed webkit2gtk-4.1 xorg-server-xvfb xorg-xauth dbus python ttf-dejavu
  tar -xJf "$1.tar.xz" -C /opt
  ln -s /opt/okx-trading/okx-trading /usr/bin/okx-trading
elif [[ -f /etc/debian_version ]]; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -y --no-install-recommends "./$1.deb" xvfb xauth dbus-x11 python3 util-linux fonts-dejavu-core
elif [[ -f /etc/fedora-release ]]; then
  dnf install -y --setopt=install_weak_deps=False "./$1.rpm" xorg-x11-server-Xvfb xorg-x11-xauth \
    dbus-daemon python3 util-linux-core dejavu-sans-fonts
else
  exit 1
fi
test "$(readlink -f /usr/bin/okx-trading)" = /opt/okx-trading/okx-trading
ldd /opt/okx-trading/okx-trading | tee /tmp/dependencies
ldd /opt/okx-trading/node | tee -a /tmp/dependencies
if grep -F 'not found' /tmp/dependencies; then exit 1; fi
/opt/okx-trading/node -e 'require("node:sqlite")'
setpriv --reuid=nobody --regid="$(id -g nobody)" --clear-groups bash /tests/test.sh /usr/bin/okx-trading
