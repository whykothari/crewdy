#!/usr/bin/env bash
# Makes the .deb and the AppImage on Linux. The packages are for the processor that builds them.
# Build on Ubuntu 24.04, because a package does not run on a system that is older than its build system.
set -euo pipefail
cd "$(dirname "$0")/.."

# npx keeps the Tauri CLI out of the repo. The settings are in crates/app/tauri.linux.conf.json.
# The CLI adds the tray library to the packages only when it sees this feature, and it does not look in the workspace Cargo.toml.
npx --yes @tauri-apps/cli@2.13.1 build --ci --features tauri/tray-icon -- --locked
ls -lh target/release/bundle/deb/*.deb target/release/bundle/appimage/*.AppImage
