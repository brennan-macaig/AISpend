#!/usr/bin/env bash
cd "$(dirname "$0")" && source ./env.sh && cd src-tauri && cargo tauri dev
