#!/usr/bin/env bash
# Build Reze.app (universal: Apple silicon + Intel) and a drag-to-Applications
# DMG. Usage: packaging/macos/make-dmg.sh VERSION OUTDIR
# The app is ad-hoc signed (Apple silicon refuses unsigned code); without a
# Developer ID it is not notarized, so the first open needs right-click → Open.
set -euo pipefail
version=${1:?version}
out=$(mkdir -p "${2:?outdir}" && cd "$2" && pwd)
root=$(cd "$(dirname "$0")/../.." && pwd)
manifest="$root/desktop/macos-native/Cargo.toml"
target=${CARGO_TARGET_DIR:-$root/desktop/macos-native/target}
export MACOSX_DEPLOYMENT_TARGET=11.0

for triple in aarch64-apple-darwin x86_64-apple-darwin; do
  cargo build --locked --release --manifest-path "$manifest" --target "$triple"
  # The shared engine exports PDF, Obsidian ZIP and portable notes.
  cargo build --locked --release --manifest-path "$root/smd-core/Cargo.toml" --bin smd-engine --target "$triple"
done

app="$out/Reze.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
lipo -create -output "$app/Contents/MacOS/Reze" \
  "$target/aarch64-apple-darwin/release/Reze" "$target/x86_64-apple-darwin/release/Reze"
lipo -create -output "$app/Contents/MacOS/smd-engine" \
  "$target/aarch64-apple-darwin/release/smd-engine" "$target/x86_64-apple-darwin/release/smd-engine"
cp "$root/desktop/brand/icon.icns" "$app/Contents/Resources/Reze.icns"
cp "$root/LICENSE" "$app/Contents/Resources/LICENSE.txt"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key><string>dev.agichaos.reze</string>
  <key>CFBundleName</key><string>Reze</string>
  <key>CFBundleDisplayName</key><string>Reze</string>
  <key>CFBundleExecutable</key><string>Reze</string>
  <key>CFBundleIconFile</key><string>Reze</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version%%-*}</string>
  <key>CFBundleVersion</key><string>${version}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSHumanReadableCopyright</key><string>MIT licence</string>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>Note</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array><string>reze</string><string>smd</string><string>fmd</string><string>md</string><string>markdown</string></array>
    </dict>
  </array>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app/Contents/MacOS/smd-engine"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
lipo -archs "$app/Contents/MacOS/Reze"

stage=$(mktemp -d)
cp -R "$app" "$stage/"
ln -s /Applications "$stage/Applications"
dmg="$out/Reze-$version-macos-universal.dmg"
rm -f "$dmg"
hdiutil create -quiet -volname "Reze $version" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$dmg"
rm -rf "$stage"
echo "$dmg"
