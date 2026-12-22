#!/usr/bin/env bash
set -euo pipefail
version=$(node -p "require('./desktop/package.json').version")
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
tag=v$version
files=()
for arch in x64 arm64; do
  dir="$1/okx-linux-$arch"
  base="OKX-Trading-$version-Linux-$arch"
  # Generate the expected manifest rather than trusting file paths from an artifact.
  (cd "$dir" && sha256sum "$base.deb" "$base.rpm" "$base.tar.xz" | diff -u "$base.sha256" -)
  files+=("$dir/$base.deb" "$dir/$base.rpm" "$dir/$base.tar.xz" "$dir/$base.sha256")
done

# Inspect every asset before uploading any of them. A retry can fill missing files
# after a partial network failure, but must never change an existing download.
assets=$(gh api "repos/$GH_REPO/releases/tags/$tag" --jq '.assets[] | [.name, .digest] | @tsv')
pending=()
for file in "${files[@]}"; do
  name=$(basename "$file")
  expected="sha256:$(sha256sum "$file" | cut -d' ' -f1)"
  digest=$(awk -F'\t' -v name="$name" '$1==name {print $2}' <<< "$assets")
  if [[ -n "$digest" && "$digest" != "$expected" ]]; then
    echo "Release already has a different $name. Use a new version." >&2
    exit 1
  fi
  if [[ -z "$digest" ]]; then pending+=("$file"); fi
done
if (( ${#pending[@]} )); then gh release upload "$tag" "${pending[@]}"; fi
assets=$(gh api "repos/$GH_REPO/releases/tags/$tag" --jq '.assets[] | [.name, .digest] | @tsv')
for file in "${files[@]}"; do
  expected="sha256:$(sha256sum "$file" | cut -d' ' -f1)"
  grep -Fxq "$(basename "$file")"$'\t'"$expected" <<< "$assets"
done
echo "Verified all eight Linux files on $tag."
