#!/usr/bin/env bash
# Builds Quire and releases it on https://github.com/shozed/quire, where Quire finds the update.
# What is new can be passed as text, in Markdown: scripts/release.sh "- Tabs can be pinned"
#
# For all systems at once there is ../../scripts/release.sh. That passes --into and a folder, which gets what
# there is to release of the app that is built already, and nothing goes out.
#
# Pass --key once, before the first release. It makes the key that updates are signed with. Pass --certificate
# once as well. It makes what the app itself is signed with, so that macOS does not ask for access to the
# calendars and to folders again after every update.
set -euo pipefail
cd "$(dirname "$0")/.."
. ../../scripts/releasing.sh

if [ "${1:-}" = --key ]; then
  sparkle=$("$shared/sparkle.sh")
  "$sparkle/bin/generate_keys" >/dev/null
  "$sparkle/bin/generate_keys" -p > "$key"
  echo "The key is in your Keychain. Its public half is in $key, which belongs in Git."
  echo "Keep a copy of the key somewhere safe. Without it, no Quire can be updated any more:"
  echo "  $sparkle/bin/generate_keys -x quire-update-key.txt"
  exit
fi

if [ "${1:-}" = --certificate ]; then
  name="Quire Signing"
  if security find-identity -p codesigning | grep -qF "\"$name\""; then
    echo "The certificate “${name}” is in your Keychain already."
    exit
  fi
  own=$(mktemp -d)
  trap 'rm -rf "$own"' EXIT
  # Nobody has to trust it: macOS only looks at whether it is still the same one.
  cat > "$own/request" <<REQUEST
[req]
distinguished_name = who
x509_extensions = what
prompt = no
[who]
CN = $name
[what]
basicConstraints = critical, CA:false
keyUsage = critical, digitalSignature
extendedKeyUsage = critical, codeSigning
REQUEST
  /usr/bin/openssl req -x509 -newkey rsa:2048 -nodes -days 9125 -config "$own/request" \
    -keyout "$own/key" -out "$own/certificate" 2>/dev/null
  # It is only locked for the way into the Keychain, which takes none without a password. The key gets the name
  # of the file there.
  /usr/bin/openssl pkcs12 -export -name "$name" -inkey "$own/key" -in "$own/certificate" \
    -out "$own/$name.p12" -passout pass:quire
  security import "$own/$name.p12" -P quire -T /usr/bin/codesign
  echo "The certificate “${name}” is in your Keychain, and scripts/bundle.sh signs with it from now on."
  echo "macOS asks whether codesign may use it; choose Always Allow. Keep a copy somewhere safe: with"
  echo "another one, everybody is asked for access again. Keychain Access exports it, under My Certificates."
  exit
fi

version=$(version_in .)
folder=
if [ "${1:-}" = --into ]; then
  folder=$2
  sparkle=$("$shared/sparkle.sh")
else
  if is_out "$version"; then
    echo "$version is out already. Give Cargo.toml the next version first." >&2
    exit 1
  fi
  check_releasing mac
  scripts/bundle.sh --no-install
fi
if [ ! -d dist/Quire.app ]; then
  echo "There is no dist/Quire.app. scripts/bundle.sh --no-install makes it." >&2
  exit 1
fi
tag=$(tag_of "$version")
if [ "$(plutil -extract CFBundleShortVersionString raw dist/Quire.app/Contents/Info.plist)" != "$tag" ]; then
  echo "dist/Quire.app is not of $tag, which is the version in Cargo.toml." >&2
  exit 1
fi
codesign --verify --deep --strict dist/Quire.app
if codesign -dv dist/Quire.app 2>&1 | grep -qx "Signature=adhoc"; then
  echo "dist/Quire.app has no certificate, so macOS will ask for access to the calendars again after this" >&2
  echo "update. apps/mac/scripts/release.sh --certificate makes one; then build it again." >&2
fi

zip=quire-macOS-arm64.zip
rm -f "dist/$zip"
ditto -c -k --keepParent dist/Quire.app "dist/$zip"
signature=$("$sparkle/bin/sign_update" "dist/$zip")
build=$(plutil -extract CFBundleVersion raw dist/Quire.app/Contents/Info.plist)
system=$(plutil -extract LSMinimumSystemVersion raw dist/Quire.app/Contents/Info.plist)

cat > dist/appcast.xml <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
  <channel>
    <title>Quire</title>
    <item>
      <title>$tag</title>
      <pubDate>$(LC_ALL=C date "+%a, %d %b %Y %H:%M:%S %z")</pubDate>
      <sparkle:version>$build</sparkle:version>
      <sparkle:shortVersionString>$tag</sparkle:shortVersionString>
      <sparkle:minimumSystemVersion>$system</sparkle:minimumSystemVersion>
      <sparkle:hardwareRequirements>arm64</sparkle:hardwareRequirements>
      <enclosure url="$home/releases/download/$tag/$zip" type="application/octet-stream" $signature/>
    </item>
  </channel>
</rss>
XML

if [ -n "$folder" ]; then
  cp "dist/$zip" dist/appcast.xml "$folder/"
  exit
fi
folder=$(mktemp -d)
cp "dist/$zip" dist/appcast.xml "$folder/"
publish "$folder" "$version" "release $tag" "${1:-}"
rm -r "$folder"
