#!/usr/bin/env bash
# Run in a fresh Debian or Fedora container with the release directory mounted read-only.
set -euo pipefail
[[ -f /.dockerenv && $1 =~ ^OKX-Trading-[0-9.]+-Linux-(x64|arm64)$ ]]
cd /packages
if [[ -f /etc/debian_version ]]; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  apt-get install -y --no-install-recommends "./$1.deb" xvfb xauth dbus-x11 python3 util-linux fonts-dejavu-core
else
  dnf install -y --setopt=install_weak_deps=False "./$1.rpm" xorg-x11-server-Xvfb xorg-x11-xauth \
    dbus-daemon python3 util-linux-core dejavu-sans-fonts
fi
test "$(readlink -f /usr/bin/okx-trading)" = /opt/okx-trading/okx-trading
ldd /opt/okx-trading/okx-trading | tee /tmp/dependencies
ldd /opt/okx-trading/node | tee -a /tmp/dependencies
if grep -F 'not found' /tmp/dependencies; then exit 1; fi
/opt/okx-trading/node -e 'require("node:sqlite")'
setpriv --reuid=nobody --regid="$(id -g nobody)" --clear-groups bash /tests/test.sh /usr/bin/okx-trading
