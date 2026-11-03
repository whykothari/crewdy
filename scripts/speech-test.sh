#!/usr/bin/env bash
# Speaks test phrases with the macOS voice, then runs them through the real on-device transcriber.
set -euo pipefail
cd "$(dirname "$0")/.."

swift build --product intercom-check
check=.build/debug/intercom-check
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cat > "$work/config.json" <<'JSON'
{ "agents": [
  { "name": "Atlas", "tool": "command", "run": ["/bin/echo"] },
  { "name": "Juno", "tool": "command", "run": ["/bin/echo"] },
  { "name": "Grok bot", "aliases": ["Rockbot", "Rock bot"], "tool": "command", "run": ["/bin/echo"] }
] }
JSON

failures=0
expect() {
  local label=$1 phrase=$2 pattern=$3
  say -o "$work/phrase.aiff" "$phrase [[slnc 7000]]"
  local output
  output=$("$check" --config "$work/config.json" listen "$work/phrase.aiff")
  if grep -qiE "$pattern" <<<"$output"; then
    echo "PASS $label"
  else
    echo "FAIL $label"
    echo "$output"
    failures=$((failures + 1))
  fi
}

expect "name then command" "Atlas, fix the login test." "^send Atlas: .*login"
expect "hey before the name" "Hey Juno, write the release notes." "^send Juno: .*release"
expect "two word name" "Grok bot, what is new today?" "^send Grok bot: .*new"
expect "cancel stops the send" "Atlas, delete the old branch. [[slnc 2500]] Cancel." "^cancelled Atlas"

say -o "$work/twice.aiff" "Atlas, write the first note. [[slnc 7000]] Atlas, write the second note. [[slnc 7000]]"
second=$("$check" --config "$work/config.json" listen "$work/twice.aiff" | grep '^send ' | tail -1)
if grep -qi 'second' <<<"$second" && ! grep -qi 'first' <<<"$second"; then
  echo "PASS second command has no old words"
else
  echo "FAIL second command: $second"
  failures=$((failures + 1))
fi

say -o "$work/quiet.aiff" "I read an old atlas at the library yesterday. [[slnc 7000]]"
if "$check" --config "$work/config.json" listen "$work/quiet.aiff" | grep -qE '^(heard|send) '; then
  echo "FAIL false start on a name inside a sentence"
  failures=$((failures + 1))
else
  echo "PASS no false start"
fi

say -o "$work/cancel.aiff" "Atlas, delete the old branch. [[slnc 2500]] Cancel. [[slnc 7000]]"
if "$check" --config "$work/config.json" listen "$work/cancel.aiff" | grep -qE '^send '; then
  echo "FAIL a send happened after cancel"
  failures=$((failures + 1))
else
  echo "PASS no send after cancel"
fi

exit "$failures"
