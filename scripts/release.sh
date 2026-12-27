#!/usr/bin/env bash
# Builds Quire for all systems and releases all of it at once on https://github.com/shozed/quire,
# where Quire finds the update. What is new can be passed as text, in Markdown:
#   scripts/release.sh "- Tabs can be pinned"
#
# Pass --built before that to release what scripts/bundle.sh has made already, as it is.
#
# For the Mac that has the key of the updates in its Keychain. All apps have to be of the same version, and all
# have to build, or nothing is released. The scripts/release.sh of each app releases just that one.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/releasing.sh

built=
if [ "${1:-}" = --built ]; then
  built=1
  shift
fi
case "${1:-}" in
--*)
  sed -n '2,/^set/{/^#/s/^# \{0,1\}//p;}' scripts/release.sh >&2
  exit 1
  ;;
esac
notes=${1:-}

version=$(version_in apps/mac)
for app in windows linux; do
  if [ "$(version_in "apps/$app")" != "$version" ]; then
    echo "The apps are of different versions. Give the Cargo.toml of each the same one first:" >&2
    for app in mac windows linux; do echo "  $app	$(version_in "apps/$app")" >&2; done
    exit 1
  fi
done
if is_out "$version"; then
  echo "$version is out already. Give the Cargo.toml of each app the next version first." >&2
  exit 1
fi
check_releasing mac windows linux

if [ -z "$built" ]; then scripts/bundle.sh; fi

folder=$(mktemp -d)
for app in mac windows linux; do "apps/$app/scripts/release.sh" --into "$folder"; done
echo
echo "Quire $(tag_of "$version"), to be released:"
(cd "$folder" && du -h -- * | grep -v '\.sig$')
publish "$folder" "$version" "release $(tag_of "$version")" "$notes"
rm -r "$folder"
