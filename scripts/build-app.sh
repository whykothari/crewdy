#!/usr/bin/env bash
# Builds .build/Intercom.app. macOS shows the mic prompt only for a bundled, signed app.
set -euo pipefail
cd "$(dirname "$0")/.."

swift build -c release --product Intercom

app=.build/Intercom.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp .build/release/Intercom "$app/Contents/MacOS/Intercom"
cp Resources/Info.plist "$app/Contents/Info.plist"
cp Resources/intercom.example.json "$app/Contents/Resources/intercom.example.json"
codesign --force --sign - "$app"
echo "$app"
