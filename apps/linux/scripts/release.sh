#!/usr/bin/env bash
# Signs Quire for Linux and releases it on https://github.com/shozed/quire, where Quire finds the
# update. For the Mac that has the key in its Keychain, once all of it has been made:
#   scripts/bundle.sh --fedora --arch --debian --x64 --arm64
# It takes what is in dist of the version in Cargo.toml. Pass what is new, in Markdown, if anything is to be
# said:
#   scripts/release.sh "- Tabs can be pinned"
#
# For all systems at once there is ../../scripts/release.sh. That passes --into and a folder, which gets the
# files and their signatures, and nothing goes out.
set -euo pipefail
cd "$(dirname "$0")/.."
. ../../scripts/releasing.sh

version=$(version_in .)

# What each is in a release, where its name stays the same from one version to the next, and what it is here.
names=() files=()
for cpu in x64:x86_64:amd64 arm64:aarch64:arm64; do
  IFS=: read -r cpu other debian <<< "$cpu"
  name=quire-linux-$cpu
  names+=("$name" "$name.rpm" "$name.pkg.tar.zst" "$name.deb")
  files+=("dist/$name" "dist/quire-$version-1.$other.rpm" "dist/quire-$version-1-$other.pkg.tar.zst"
    "dist/quire_${version}_$debian.deb")
done
for file in "${files[@]}"; do
  if [ ! -f "$file" ]; then
    echo "There is no $file. scripts/bundle.sh --fedora --arch --debian --x64 --arm64 makes all of them." >&2
    exit 1
  fi
done
for file in dist/quire-linux-x64 dist/quire-linux-arm64; do check_version "$file" "$version"; done

if [ "${1:-}" = --into ]; then
  sparkle=$("$shared/sparkle.sh")
  for index in "${!files[@]}"; do sign "${files[$index]}" "$2" "${names[$index]}"; done
  exit
fi
check_releasing linux
folder=$(mktemp -d)
for index in "${!files[@]}"; do sign "${files[$index]}" "$folder" "${names[$index]}"; done
publish "$folder" "$version" "release $(tag_of "$version") for Linux" "${1:-}"
rm -r "$folder"
