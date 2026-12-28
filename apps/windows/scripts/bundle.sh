#!/usr/bin/env bash
# Builds Quire for Windows on a Mac or on Linux, for both kinds of processor or for one:
#   scripts/bundle.sh
#   scripts/bundle.sh --x64
#   scripts/bundle.sh --arm64
# With both it also makes the installer, dist/quire-windows-setup.exe.
# They come out where scripts\bundle.ps1 has them on Windows, under the names that they have in a release.
# It takes OrbStack on a Mac, and Podman or Docker elsewhere.
set -euo pipefail
cd "$(dirname "$0")/.."

kinds=()
for given in "$@"; do
  case "$given" in
  --x64 | --arm64) kinds+=("${given#--}") ;;
  *)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' "$0" >&2
    exit 1
    ;;
  esac
done
if [ ${#kinds[@]} = 0 ]; then kinds=(x64 arm64); fi

exec scripts/container.sh scripts/programs.sh "${kinds[@]}"
