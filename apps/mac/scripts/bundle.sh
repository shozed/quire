#!/usr/bin/env bash
# Builds Quire.app into dist/ and installs it. Pass --debug for a quick build, and --no-install to leave
# /Applications as it is; anything else goes to cargo.
set -euo pipefail
cd "$(dirname "$0")/.."

profile=release
install=yes
args=()
for arg in "$@"; do
  case "$arg" in
    --debug) profile=debug ;;
    --no-install) install= ;;
    *) args+=("$arg") ;;
  esac
done
[ "$profile" = release ] && args+=(--release)
cargo build ${args[@]+"${args[@]}"}

app=dist/Quire.app
# With a certificate, macOS knows each new Quire for the one that it has given access to the calendars and to
# folders. Without one it asks again after every update. scripts/release.sh --certificate makes it.
sign=$(security find-identity -p codesigning | awk '/"Quire Signing"/ { print $2; exit }')
sign=${sign:--}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
# Until 27.1 versions were like 2027.1.22, and Sparkle never goes back to a lower one. So it goes by a number that
# nobody else sees, which is 2700.1.0 for 27.1.
build=$((${version%%.*} * 100)).${version#*.}
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "${CARGO_TARGET_DIR:-target}/$profile/quire" "$app/Contents/MacOS/Quire"

# scripts/icon.sh makes it from assets/Quire.icon.
cp assets/Assets.car "$app/Contents/Resources/"

# What takes back the reminders of a Quire from before 27.3. It has no ending, so that macOS knows of no app with
# the old name, and Quire runs a copy of it.
old="$app/Contents/Resources/Old Name"
mkdir -p "$old/Contents/MacOS"
clang -Os -fobjc-arc -mmacosx-version-min=26.0 -framework CoreServices -framework Foundation \
  -framework UserNotifications -o "$old/Contents/MacOS/Quire" scripts/old_name.m
cat > "$old/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key><string>Quire</string>
	<key>CFBundleIdentifier</key><string>app.quire.Quire</string>
	<key>CFBundleName</key><string>Quire</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleVersion</key><string>1</string>
	<key>LSUIElement</key><true/>
</dict>
</plist>
PLIST
codesign --force --sign "$sign" "$old"

# Updates are only for a Quire that knows the key they are signed with; scripts/release.sh --key makes it.
updates=
if [ -f ../../scripts/update-key.pub ]; then
  sparkle=$(../../scripts/sparkle.sh)
  framework="$app/Contents/Frameworks/Sparkle.framework"
  mkdir -p "$app/Contents/Frameworks"
  ditto "$sparkle/Sparkle.framework" "$framework"
  cp "$sparkle/LICENSE" "$app/Contents/Resources/Sparkle License.txt"
  # What is only for building with it, and for apps in a sandbox.
  for part in Headers PrivateHeaders Modules XPCServices; do
    rm -rf "$framework/$part" "$framework/Versions/B/$part"
  done
  # From the inside out, as the signature of a bundle covers those within it.
  for part in Autoupdate Updater.app; do
    codesign --force --sign "$sign" "$framework/Versions/B/$part"
  done
  codesign --force --sign "$sign" "$framework"
  updates="<key>SUPublicEDKey</key><string>$(cat ../../scripts/update-key.pub)</string>
	<key>SUFeedURL</key><string>https://raw.githubusercontent.com/shozed/quire/updates/appcast.xml</string>
	<key>SUEnableAutomaticChecks</key><true/>
	<key>SUAutomaticallyUpdate</key><true/>"
fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key><string>en_GB</string>
	<key>CFBundleLocalizations</key><array><string>en_GB</string></array>
	<key>CFBundleExecutable</key><string>Quire</string>
	<key>CFBundleIconName</key><string>Quire</string>
	<key>CFBundleIdentifier</key><string>co.shoze.quire</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>Quire</string>
	<key>CFBundleDisplayName</key><string>Quire</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>${version%.0}</string>
	<key>CFBundleVersion</key><string>$build</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
	<key>LSMinimumSystemVersion</key><string>26.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSPrincipalClass</key><string>NSApplication</string>
	$updates
	<key>CFBundleURLTypes</key>
	<array><dict>
		<key>CFBundleURLName</key><string>co.shoze.quire.page</string>
		<key>CFBundleURLSchemes</key><array><string>quire</string></array>
	</dict></array>
	<key>NSCalendarsFullAccessUsageDescription</key><string>Quire shows the databases you choose in the calendars you choose, and keeps them up to date there.</string>
	<key>NSDesktopFolderUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSDocumentsFolderUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSDownloadsFolderUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSFileProviderDomainUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSNetworkVolumesUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSRemovableVolumesUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
</dict>
</plist>
PLIST

codesign --force --sign "$sign" "$app"
if [ "$sign" = - ]; then echo "built $app, without a certificate"; else echo "built $app"; fi

[ "$install" ] || exit 0
killall Quire 2>/dev/null || true
rm -rf /Applications/Quire.app && cp -R dist/Quire.app /Applications/
