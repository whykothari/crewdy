#!/usr/bin/env bash
# Builds the app and its tests on Debian, to find Linux build errors from a Mac. Needs a running Docker engine.
set -euo pipefail
cd "$(dirname "$0")/.."

docker build -t crewdy-linux - < scripts/linux.Dockerfile
# The volumes keep the Linux build cache apart from the macOS target folder.
docker run --rm \
  -v "$PWD":/src \
  -v crewdy-linux-target:/src/target \
  -v crewdy-linux-cargo:/usr/local/cargo/registry \
  crewdy-linux cargo build --locked --all-targets
