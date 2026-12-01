# Source this file ("source env.sh") to use the project-local Rust toolchain.
# Everything lives in ./.toolchain, nothing is installed system-wide. Delete that folder to uninstall.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")" && pwd)"
export RUSTUP_HOME="$ROOT/.toolchain/rustup"
export CARGO_HOME="$ROOT/.toolchain/cargo"
export PATH="$CARGO_HOME/bin:$PATH"
echo "AI Usage Tray env active (Rust toolchain: $ROOT/.toolchain)"
