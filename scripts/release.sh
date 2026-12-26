#!/usr/bin/env bash
# Makes what a release needs: dist/quire-macOS-arm64.zip and dist/appcast.xml. Both go into a release of
# https://github.com/shozed/quire-releases, and Quire finds the update from there.
#
# Pass --key once, before the first release. It makes the key that updates are signed with.
set -euo pipefail
cd "$(dirname "$0")/.."

key=scripts/update-key.pub
releases=https://github.com/shozed/quire-releases/releases
feed=https://raw.githubusercontent.com/shozed/quire-releases/main/appcast.xml
sparkle=$(scripts/sparkle.sh)

if [ "${1:-}" = --key ]; then
  "$sparkle/bin/generate_keys" >/dev/null
  "$sparkle/bin/generate_keys" -p > "$key"
  echo "The key is in your Keychain. Its public half is in $key, which belongs in Git."
  echo "Keep a copy of the key somewhere safe. Without it, no Quire can be updated any more:"
  echo "  $sparkle/bin/generate_keys -x quire-update-key.txt"
  exit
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
if curl -fsSL "$feed" 2>/dev/null | grep -q "<sparkle:version>$version</sparkle:version>"; then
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
      <enclosure url="$releases/download/$version/$zip" type="application/octet-stream" $signature/>
    </item>
  </channel>
</rss>
XML

echo
echo "Quire $version is ready. Put these two into a release, with what is new as its text:"
echo "  dist/$zip"
echo "  dist/appcast.xml"
echo "  $releases/new?tag=$version&title=$version"
