#!/usr/bin/env bash
# Tests frontend/src in Chromium and WebKit: first with a fake Tauri bridge (mock.js), then against the real Rust
# core through `crewdy serve --test`. Then it checks speed and memory.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo build -p crewdy

# npx keeps Playwright out of the repo. The tests load it with require, which reads NODE_PATH.
# The version is also in test-all.sh and .github/workflows/checks.yml. Change all three together.
npx --yes --package=playwright@1.66.1 -- bash -c '
  set -euo pipefail
  export NODE_PATH="$(dirname "$(command -v playwright)")/.."
  playwright install chromium webkit
  for engine in chromium webkit; do
    node frontend/tests/run.mjs page "$engine"
    node frontend/tests/run.mjs server "$engine"
  done
  node frontend/tests/profile.test.mjs
'
