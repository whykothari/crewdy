#!/usr/bin/env bash
# Runs every test layer and writes one report page: target/test-report/index.html.
# Each layer gets its pass or fail, its time, its last output lines, and its screenshots.
# Speech tests (crates/core/tests/flow.rs) are not here yet. Run them alone, outside the Claude Code sandbox.
set -uo pipefail
cd "$(dirname "$0")/.."

report=target/test-report
rm -rf "$report"
mkdir -p "$report/shots" "$report/logs"
export SHOTS="$PWD/$report/shots"

layer() {
  local id="$1" name="$2"
  shift 2
  local start=$SECONDS
  "$@" >"$report/logs/$id.log" 2>&1
  local code=$?
  printf '%s\t%s\t%s\t%s\n' "$id" "$name" "$code" "$((SECONDS - start))" >>"$report/layers.tsv"
  echo "$name: $([ "$code" = 0 ] && echo pass || echo FAIL) in $((SECONDS - start))s"
  [ "$code" = 0 ] || grep '^FAIL' "$report/logs/$id.log"
}

layer unit "Rust unit tests" cargo test --workspace --lib --bins
layer clippy "Rust lint (clippy)" cargo clippy --all-targets -- -D warnings
layer build "App build" cargo build -p crewdy

# The version is also in test-ui.sh and .github/workflows/checks.yml. Change all three together.
playwright() {
  npx --yes --package=playwright@1.66.1 -- bash -c "
    set -euo pipefail
    export NODE_PATH=\"\$(dirname \"\$(command -v playwright)\")/..\"
    playwright install chromium webkit >/dev/null 2>&1
    $1
  "
}
# Two browsers at a time. More would slow each other down, and the tests have time limits.
layer server-chromium "Real server, Chromium" playwright "node frontend/tests/run.mjs server chromium" &
layer server-webkit "Real server, WebKit" playwright "node frontend/tests/run.mjs server webkit" &
wait
layer mock-chromium "Page with mock, Chromium" playwright "node frontend/tests/run.mjs page chromium" &
layer mock-webkit "Page with mock, WebKit" playwright "node frontend/tests/run.mjs page webkit" &
wait
layer profile "Page speed and memory" playwright "node frontend/tests/profile.test.mjs"

node scripts/report.mjs "$report" || { echo "The report page failed"; exit 1; }
echo "Report: $PWD/$report/index.html"
! cut -f3 "$report/layers.tsv" | grep -qv '^0$'
