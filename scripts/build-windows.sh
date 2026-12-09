#!/bin/bash
# Cross-compile the Windows .exe on macOS. See windows-app/README.md.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

source "$SCRIPT_DIR/rust-env.sh"
# RUSTFLAGS would reach the host's build scripts too. Keep the flags on the
# Windows target instead, and repeat the static C runtime configured in
# windows-app/.cargo/config.toml, which this variable overrides.
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-C target-feature=+crt-static ${RUSTFLAGS}"
unset RUSTFLAGS

cd "$PROJECT_DIR/windows-app"

# Build with rustup's toolchain, which is where the Windows target gets
# installed; Homebrew's `rust` otherwise shadows it on macOS.
if RUSTC="$(rustup which rustc 2>/dev/null)" && [ -n "$RUSTC" ]; then
    export PATH="$(dirname "$RUSTC"):$PATH"
fi

cargo build --release --target x86_64-pc-windows-gnu

echo "==> Done! $(pwd)/target/x86_64-pc-windows-gnu/release/audio-input-windows.exe"
