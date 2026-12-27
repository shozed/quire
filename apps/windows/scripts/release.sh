#!/usr/bin/env bash
# Signs Quire for Windows and releases it on https://github.com/shozed/quire, where Quire finds
# the update. For the Mac that has the key in its Keychain, once scripts/bundle.sh has made the programs, or
# scripts\bundle.ps1 on Windows. Pass one or both, and what is new, in Markdown, if anything is to be said:
#   scripts/release.sh dist/quire-windows-arm64.exe dist/quire-windows-x64.exe "- Tabs can be pinned"
#
# For all systems at once there is ../../scripts/release.sh. That passes --into and a folder, which gets both
# programs from dist and their signatures, and nothing goes out.
set -euo pipefail
from=$PWD
cd "$(dirname "$0")/.."
. ../../scripts/releasing.sh

folder=
if [ "${1:-}" = --into ]; then
  folder=$2
  from=$PWD
  set -- dist/quire-windows-arm64.exe dist/quire-windows-x64.exe
fi
files=()
notes=
for given in "$@"; do
  case "$given" in
    *quire-windows-arm64.exe | *quire-windows-x64.exe)
      case "$given" in /*) file=$given ;; *) file=$from/$given ;; esac
      if [ ! -f "$file" ]; then
        echo "There is no $file" >&2
        exit 1
      fi
      files+=("$file")
      ;;
    *) notes=$given ;;
  esac
done
if [ ${#files[@]} = 0 ]; then
  echo "Pass quire-windows-arm64.exe, quire-windows-x64.exe or both. scripts/bundle.sh makes them." >&2
  exit 1
fi

version=$(version_in .)
for file in "${files[@]}"; do check_version "$file" "$version"; done

if [ -n "$folder" ]; then
  sparkle=$("$shared/sparkle.sh")
  for file in "${files[@]}"; do sign "$file" "$folder" "$(basename "$file")"; done
  exit
fi
check_releasing windows
folder=$(mktemp -d)
for file in "${files[@]}"; do sign "$file" "$folder" "$(basename "$file")"; done
publish "$folder" "$version" "release $(tag_of "$version") for Windows" "$notes"
rm -r "$folder"
