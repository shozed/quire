#!/usr/bin/env bash
# Builds Quire and releases it on https://github.com/shozed/quire-releases, where Quire finds the update.
# What is new can be passed as text, in Markdown: scripts/release.sh "- Tabs can be pinned"
#
# It goes there by way of the copy of that repository beside this one, on a branch of its own. The workflow
# there, which is scripts/publish.yml, makes the release of it.
#
# Pass --key once, before the first release. It makes the key that updates are signed with.
set -euo pipefail
cd "$(dirname "$0")/.."

key=../../scripts/update-key.pub
there=$(cd ../../.. && pwd)/quire-releases
home=https://github.com/shozed/quire-releases
sparkle=$(../../scripts/sparkle.sh)

if [ "${1:-}" = --key ]; then
  "$sparkle/bin/generate_keys" >/dev/null
  "$sparkle/bin/generate_keys" -p > "$key"
  echo "The key is in your Keychain. Its public half is in $key, which belongs in Git."
  echo "Keep a copy of the key somewhere safe. Without it, no Quire can be updated any more:"
  echo "  $sparkle/bin/generate_keys -x quire-update-key.txt"
  exit
fi

notes=${1:-}
if [ ! -d "$there/.git" ]; then
  echo "There is no copy of quire-releases beside Quire's own. Get one with" >&2
  echo "  git clone git@github.com:shozed/quire-releases.git $there" >&2
  exit 1
fi
if [ ! -f "$key" ]; then
  echo "There is no key to sign updates with yet. Make one with scripts/release.sh --key" >&2
  exit 1
fi
if [ "$("$sparkle/bin/generate_keys" -p)" != "$(cat "$key")" ]; then
  echo "The key in your Keychain is not the one in $key, so no Quire would take the update." >&2
  exit 1
fi

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
is_out() {
  curl -fsIL -o /dev/null "$home/releases/download/$version/appcast.xml" 2>/dev/null
}
if is_out; then
  echo "$version is out already. Give Cargo.toml the next version first." >&2
  exit 1
fi

scripts/bundle.sh --no-install
codesign --verify --deep --strict dist/Quire.app

zip=quire-macOS-arm64.zip
rm -f "dist/$zip"
ditto -c -k --keepParent dist/Quire.app "dist/$zip"
signature=$("$sparkle/bin/sign_update" "dist/$zip")
system=$(plutil -extract LSMinimumSystemVersion raw dist/Quire.app/Contents/Info.plist)

cat > dist/appcast.xml <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Quire</title>
    <item>
      <title>$version</title>
      <pubDate>$(LC_ALL=C date "+%a, %d %b %Y %H:%M:%S %z")</pubDate>
      <sparkle:version>$version</sparkle:version>
      <sparkle:shortVersionString>$version</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>$system</sparkle:minimumSystemVersion>
      <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
      <enclosure url="$home/releases/download/$version/$zip" type="application/octet-stream" $signature/>
    </item>
  </channel>
</rss>
XML

# In a folder of its own, so that whatever is open in the copy is left alone. Anyone can read it, so
# fetching goes without the key for GitHub.
git -C "$there" fetch -q "$home.git" main
work=$(mktemp -d)
trap 'git -C "$there" worktree remove --force "$work"' EXIT
git -C "$there" worktree add -q --detach "$work" FETCH_HEAD

mkdir -p "$work/.github/workflows"
cp scripts/publish.yml "$work/.github/workflows/"
git -C "$work" add .github
if ! git -C "$work" diff --cached --quiet; then
  git -C "$work" commit -qm "update the workflow"
  # Before the release, and not with it: GitHub runs nothing for a branch that comes along with the
  # workflow it is for.
  git -C "$work" push -q origin HEAD:refs/heads/main
  sleep 10
fi

mkdir -p "$work/release/files"
cp "dist/$zip" dist/appcast.xml "$work/release/files/"
printf '%s' "$notes" > "$work/release/notes.md"
git -C "$work" add --force release
git -C "$work" commit -qm "release $version"
# The branch may be left from a try that failed.
git -C "$work" push -q origin "+HEAD:refs/heads/release/$version"

echo
echo "Quire $version is on its way. GitHub makes the release now, which takes a minute or so."
for _ in {1..36}; do
  if is_out; then
    echo "Quire $version is out:"
    echo "  $home/releases/tag/$version"
    exit
  fi
  sleep 5
done
echo "It is not out yet. See what became of it, or start it by hand with Run workflow, for the branch" >&2
echo "release/$version:" >&2
echo "  $home/actions/workflows/publish.yml" >&2
exit 1
