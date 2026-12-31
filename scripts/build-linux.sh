#!/usr/bin/env bash
# Makes the .deb, the .rpm, and the AppImage on Linux. The packages are for the processor that builds them.
# Build on Ubuntu 24.04, because a package does not run on a system that is older than its build system.
set -euo pipefail
cd "$(dirname "$0")/.."

# npx keeps the Tauri CLI out of the repo. The settings are in crates/app/tauri.linux.conf.json.
# The CLI fixes the version of linuxdeploy itself, but it gets the AppImage plugin from a rolling release with no version, so that download has no pin.
npx --yes @tauri-apps/cli@2.13.1 build --ci --features tray -- --locked
ls -lh target/release/bundle/deb/*.deb target/release/bundle/rpm/*.rpm target/release/bundle/appimage/*.AppImage
