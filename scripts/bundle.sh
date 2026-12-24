#!/usr/bin/env bash
# Builds Quire.app into dist/. Pass --debug for a quick build; anything else goes to cargo.
set -euo pipefail
cd "$(dirname "$0")/.."

profile=release
args=()
for arg in "$@"; do
  if [ "$arg" = --debug ]; then profile=debug; else args+=("$arg"); fi
done
[ "$profile" = release ] && args+=(--release)
cargo build ${args[@]+"${args[@]}"}

app=dist/Quire.app
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "${CARGO_TARGET_DIR:-target}/$profile/quire" "$app/Contents/MacOS/Quire"

if [ ! -f target/Quire.icns ] || [ scripts/icon.swift -nt target/Quire.icns ]; then
  rm -rf target/Quire.iconset
  swift scripts/icon.swift target/Quire.iconset
  iconutil -c icns target/Quire.iconset -o target/Quire.icns
fi
cp target/Quire.icns "$app/Contents/Resources/"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key><string>en_GB</string>
	<key>CFBundleLocalizations</key><array><string>en_GB</string></array>
	<key>CFBundleExecutable</key><string>Quire</string>
	<key>CFBundleIconFile</key><string>Quire</string>
	<key>CFBundleIdentifier</key><string>app.quire.Quire</string>
	<key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
	<key>CFBundleName</key><string>Quire</string>
	<key>CFBundleDisplayName</key><string>Quire</string>
	<key>CFBundlePackageType</key><string>APPL</string>
	<key>CFBundleShortVersionString</key><string>$version</string>
	<key>CFBundleVersion</key><string>$version</string>
	<key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
	<key>LSMinimumSystemVersion</key><string>26.0</string>
	<key>NSHighResolutionCapable</key><true/>
	<key>NSPrincipalClass</key><string>NSApplication</string>
	<key>CFBundleURLTypes</key>
	<array><dict>
		<key>CFBundleURLName</key><string>app.quire.page</string>
		<key>CFBundleURLSchemes</key><array><string>quire</string></array>
	</dict></array>
	<key>NSCalendarsFullAccessUsageDescription</key><string>Quire shows the databases you choose in calendars of their own, and keeps those up to date.</string>
	<key>NSDesktopFolderUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSDocumentsFolderUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSDownloadsFolderUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSFileProviderDomainUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSNetworkVolumesUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
	<key>NSRemovableVolumesUsageDescription</key><string>Quire keeps your notes in the folder you choose.</string>
</dict>
</plist>
PLIST

codesign --force --sign - "$app"
echo "built $app"

killall Quire && rm -rf /Applications/Quire.app && cp -R dist/Quire.app /Applications/
