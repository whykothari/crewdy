#!/usr/bin/env bash
# Tests Resources/ui in Chromium and WebKit with a fake Tauri bridge, then checks speed and memory.
set -euo pipefail
cd "$(dirname "$0")/.."

# npx keeps Playwright out of the repo. The tests load it with require, which reads NODE_PATH.
npx --yes --package=playwright -- bash -c '
  set -euo pipefail
  export NODE_PATH="$(dirname "$(command -v playwright)")/.."
  playwright install chromium webkit
  node tests/ui/app.test.mjs chromium
  node tests/ui/app.test.mjs webkit
  node tests/ui/profile.test.mjs
'
