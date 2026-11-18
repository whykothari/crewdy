#!/usr/bin/env bash
# macOS shows the microphone prompt only for a bundled, signed app.
set -euo pipefail
cd "$(dirname "$0")/.."

# .env holds the Supabase project values. It stays out of git, and agents must not read it.
if [[ -f .env ]]; then
  set -a
  source .env
  set +a
fi

cargo build --release --features tauri/custom-protocol

app=target/Crewdy.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/crewdy "$app/Contents/MacOS/Crewdy"
cp Resources/Info.plist "$app/Contents/Info.plist"
cp Resources/Crewdy.icns "$app/Contents/Resources/Crewdy.icns"

# macOS keeps the microphone permission for the app's signing identity.
# An ad-hoc signature changes with each build, so macOS asks again after each build.
# A certificate signature stays the same, so macOS asks only once.
identities=$(security find-identity -v -p codesigning)
identity=$(grep -m1 '"Developer ID Application' <<<"$identities" || grep -m1 '"Apple Development' <<<"$identities" || true)
if [[ -n "$identity" ]]; then
  hash=$(awk '{print $2}' <<<"$identity")
  kind=$(sed -E 's/.*"([^:]+):.*/\1/' <<<"$identity")
  codesign --force --sign "$hash" "$app"
  echo "Signed with your $kind certificate. macOS asks for the microphone once."
else
  codesign --force --sign - "$app"
  echo "No signing certificate found. macOS asks for the microphone again after each build." >&2
  echo "To fix this, sign in to Xcode with your Apple ID: Settings > Accounts > Manage Certificates > Apple Development." >&2
fi
# The Dock and Finder keep an old icon until Launch Services reads the new bundle.
touch "$app"
/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$app"
echo "$app"
