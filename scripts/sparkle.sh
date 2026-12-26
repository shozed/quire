#!/usr/bin/env bash
# Fetches Sparkle, which brings the updates, unless it is there already. Says which folder it is in.
set -euo pipefail
cd "$(dirname "$0")/.."

version=2.11.1
sum=d1ab0b72bb04127d1bc3c530a65521a69399149c772d18937e4b5a18a73ade98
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
