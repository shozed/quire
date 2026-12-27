#!/usr/bin/env bash
# Brings along the Quires from before 27.1, which look for updates in https://github.com/shozed/quire-releases.
# Run it once, when scripts/release.sh has released the first version here. It puts the same files there, signed
# as they are, as a last release that says where Quire is now, and says so in the README as well. A Quire that
# takes that update looks here from then on. After that, this script can go.
set -euo pipefail
cd "$(dirname "$0")/.."
. scripts/releasing.sh

tag=$(tag_of "$(version_in apps/mac)")
# One that is higher than any there, as 27.1 would not be.
last=2027.1.23
old=https://github.com/shozed/quire-releases

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone -q "$old.git" "$work/old"
cd "$work/old"
mkdir -p release/files

echo "Getting the files of Quire $tag"
curl -fsSL "$api/releases/tags/$tag" > "$work/release.json" || {
  echo "Quire $tag is not out yet. Release it with scripts/release.sh first." >&2
  exit 1
}
sed -n 's/.*"browser_download_url": *"\([^"]*\)".*/\1/p' "$work/release.json" > "$work/files"
for needed in appcast.xml quire-macOS-arm64.zip quire-windows-{x64,arm64}.exe{,.sig} \
  quire-linux-{x64,arm64}{,.rpm,.pkg.tar.zst}{,.sig}; do
  if ! grep -q "/$needed\$" "$work/files"; then
    echo "The release of Quire $tag has no $needed, so not everyone could come along." >&2
    exit 1
  fi
done
while IFS= read -r file; do
  curl -fsSL -o "release/files/${file##*/}" "$file"
done < "$work/files"

cat > README.md <<MD
# Quire has moved

Quire and all its releases are at [shozed/quire]($home) now. Get the newest version from its
[releases]($home/releases/latest).

If you have Quire already, there is nothing to do: the last release here is the first one there, and brings
you along.
MD
git add README.md
git diff --cached --quiet || git commit -qm "Quire has moved"
main=$(git rev-parse HEAD)

cat > release/notes.md <<MD
Quire has moved to $home

- Install this one as always. Quire finds all later ones in the new place by itself.
- It is Quire $tag, which comes after 2027.1.22. Versions are shorter now.
MD
git add --force release
git commit -qm "release $last, which is $tag"
git push -q git@github.com:shozed/quire-releases.git "$main:refs/heads/main" "+HEAD:refs/heads/release/$last"

home=$old
wait_for "$last"
