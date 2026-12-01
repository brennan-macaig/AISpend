#!/usr/bin/env bash
set -e
cd "$(dirname "$0")" && source ./env.sh && cd src-tauri && cargo tauri build --bundles app
echo; echo "Built: $(pwd)/target/release/bundle/macos/AI Usage Tray.app  (drag to /Applications)"
