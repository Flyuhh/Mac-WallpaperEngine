#!/bin/sh
# Builds dist/Driftpane.app, signed locally for use on this Mac.
set -eu
cd "$(dirname "$0")/.."
cargo build --release --features tauri/custom-protocol
A=dist/Driftpane.app
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
rm -rf "$A"; mkdir -p "$A/Contents/MacOS" "$A/Contents/Resources"
cp target/release/driftpane "$A/Contents/MacOS/"
cp icons/icon.icns "$A/Contents/Resources/"
cat > "$A/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Driftpane</string>
<key>CFBundleIdentifier</key><string>app.driftpane.client</string>
<key>CFBundleExecutable</key><string>driftpane</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$VERSION</string>
<key>CFBundleVersion</key><string>$VERSION</string>
<key>LSMinimumSystemVersion</key><string>14.2</string>
<key>NSHighResolutionCapable</key><true/>
<key>NSAudioCaptureUsageDescription</key><string>Lets wallpapers move with the sound your Mac is playing. Sound is only measured, never saved or sent.</string>
</dict></plist>
P
# A certificate that stays the same lets macOS remember its permissions between builds. Without one, every
# build is signed ad hoc, looks like a new app, and asks again.
ID="Driftpane Local Signing"
security find-identity -p codesigning | grep -q "\"$ID\"" || ID=-
codesign --force --sign "$ID" "$A"
echo "Built $A"
