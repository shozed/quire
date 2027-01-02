#!/usr/bin/env bash
# Puts a build where a system or a person has programs: stage.sh <quire> <folder>, such as /usr or ~/.local.
set -euo pipefail
program=$1 to=$2
here=$(cd "$(dirname "$0")/.." && pwd)
install -Dm755 "$program" "$to/bin/quire"
install -Dm644 "$here/packaging/co.shoze.quire.desktop" "$to/share/applications/co.shoze.quire.desktop"
# With the version that this is, which is called 27.1 and not 27.1.0.
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)
mkdir -p "$to/share/metainfo"
sed "s/@VERSION@/$version/; s/@TAG@/${version%.0}/; s/@DATE@/$(date -u +%F)/" \
  "$here/packaging/co.shoze.quire.metainfo.xml" > "$to/share/metainfo/co.shoze.quire.metainfo.xml"
chmod 644 "$to/share/metainfo/co.shoze.quire.metainfo.xml"
install -Dm644 "$here/assets/quire.png" "$to/share/icons/hicolor/256x256/apps/co.shoze.quire.png"
