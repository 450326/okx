#!/usr/bin/env bash
# Called from native/. Dependency sections have their own version keys.
set -eu
version=$(awk -F '"' '
  /^\[/ { package_section = ($0 ~ /^\[package\]/) }
  package_section && /^version *= *"/ { print $2; exit }
' Cargo.toml)
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-alpha\.[0-9]+)?$ ]] || exit 1
printf '%s\n' "$version"
