#!/usr/bin/env bash
# Builds Quire for all systems on a Mac: the app for macOS, the programs for Windows, and the packages for
# Fedora, Arch and Debian, the last two for Intel, AMD and ARM. Or only those that are named:
#   scripts/bundle.sh
#   scripts/bundle.sh mac windows
# Nothing is installed or released. Each is left in the dist of its app, where its scripts/release.sh looks.
set -euo pipefail
cd "$(dirname "$0")/.."

for given in "$@"; do
  case "$given" in
  mac | windows | linux) ;;
  *)
    sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' scripts/bundle.sh >&2
    exit 1
    ;;
  esac
done
if [ "$(uname -s)" != Darwin ]; then
  echo "Only a Mac can build for all systems. The scripts of each app say what works here." >&2
  exit 1
fi
if [ $# = 0 ]; then set -- mac windows linux; fi

# Ctrl-C ends all of it, and not only the one that is being built.
trap 'exit 130' INT

# One after the other, as each takes all processors.
made=() failed=()
for app in "$@"; do
  case "$app" in
  mac) options=(--no-install) ;;
  windows) options=() ;;
  linux) options=(--fedora --arch --debian --x64 --arm64) ;;
  esac
  echo "==> $app"
  # Cargo.lock has the version of Quire itself as well. Where nothing in there may change, a new one in
  # Cargo.toml would not build.
  version=$(sed -n 's/^version = "\(.*\)"/\1/p' "apps/$app/Cargo.toml" | head -1)
  sed -i '' "/^name = \"quire\"\$/{n;s/^version = .*/version = \"$version\"/;}" "apps/$app/Cargo.lock"
  started=$(mktemp)
  if "apps/$app/scripts/bundle.sh" ${options[@]+"${options[@]}"}; then
    # Older versions stay in there, so only what is from now is told.
    while IFS= read -r file; do made+=("$file"); done < <(
      find "apps/$app/dist" -mindepth 1 -maxdepth 1 -newer "$started" \( -type f -o -name '*.app' \) | sort
    )
  else
    failed+=("$app")
  fi
  rm "$started"
done

echo
for file in ${made[@]+"${made[@]}"}; do echo "$(du -sh "$file" | cut -f 1)	$file"; done
if [ ${#failed[@]} -gt 0 ]; then
  echo "Could not be built: ${failed[*]}. What went wrong is above." >&2
  exit 1
fi
