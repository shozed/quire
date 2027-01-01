#!/usr/bin/env bash
# Fetches Sparkle, which brings the updates, unless it is there already. Says which folder it is in.
set -euo pipefail
cd "$(dirname "$0")/.."

version=2.11.2
sum=5bf1bedbee125ed4de7fa2499969976ba5bd8e2a5bd0c2e3a6ad8757178ac528
folder=$PWD/target/Sparkle-$version

if [ ! -d "$folder" ]; then
  mkdir -p target
  archive=target/Sparkle-$version.tar.xz
  curl -fsSL -o "$archive" \
    "https://github.com/sparkle-project/Sparkle/releases/download/$version/Sparkle-$version.tar.xz"
  echo "$sum  $archive" | shasum -a 256 -c - >&2
  rm -rf "$folder.new" && mkdir "$folder.new"
  tar xJf "$archive" -C "$folder.new"
  mv "$folder.new" "$folder" && rm "$archive"
fi
echo "$folder"
