#!/usr/bin/env bash
# Tests frontend/src in Chromium and WebKit with a fake Tauri bridge, then checks speed and memory.
set -euo pipefail
cd "$(dirname "$0")/.."

# npx keeps Playwright out of the repo. The tests load it with require, which reads NODE_PATH.
npx --yes --package=playwright -- bash -c '
  set -euo pipefail
  export NODE_PATH="$(dirname "$(command -v playwright)")/.."
  playwright install chromium webkit
  node frontend/tests/app.test.mjs chromium
  node frontend/tests/app.test.mjs webkit
  node frontend/tests/profile.test.mjs
'
