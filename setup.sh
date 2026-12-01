#!/usr/bin/env bash
# One-time setup: installs Rust + Tauri CLI into ./.toolchain (venv-style, no system changes).
set -euo pipefail
cd "$(dirname "$0")"
if ! xcode-select -p >/dev/null 2>&1; then
  echo "Xcode Command Line Tools are required (they provide the linker). Run: xcode-select --install"; exit 1
fi
source ./env.sh
if [ ! -x "$CARGO_HOME/bin/rustup" ]; then
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --no-modify-path --default-toolchain stable
fi
if [ ! -x "$CARGO_HOME/bin/cargo-tauri" ]; then
  cargo install tauri-cli --version "^2" --locked
fi
[ -f src-tauri/icons/icon.icns ] || cargo tauri icon icon-source.png
echo; echo "Setup done. Next: ./dev.sh (run) or ./build.sh (produce the .app)"
