Name: okx-trading
Version: %{app_version}
Release: 1
Summary: OKX Trading desktop and local trading simulator
License: MIT
URL: https://github.com/450326/okx
AutoReqProv: no
Requires: libwebkit2gtk-4.1.so.0()(64bit)
Requires: libgtk-3.so.0()(64bit)
Requires: libstdc++.so.6()(64bit)
Requires: libc.so.6(GLIBC_2.35)(64bit)
%global __os_install_post %{nil}
%global debug_package %{nil}
%global _binary_payload w6.xzdio

%description
Rust and WebKitGTK desktop with bundled Node.js and a local SQLite backend.

%install
mkdir -p "%{buildroot}"
cp -a "%{source_root}/opt" "%{source_root}/usr" "%{buildroot}/"

%files
/opt/okx-trading
/usr/bin/okx-trading
/usr/share/applications/okx-trading.desktop
/usr/share/icons/hicolor/scalable/apps/okx-trading.svg
