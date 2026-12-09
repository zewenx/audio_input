#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
RUST_DIR="$SCRIPT_DIR/audio-input-core"

echo "==> Building audio-input-core Rust library..."

export PATH="$HOME/.cargo/bin:$PATH"
export CXXFLAGS="-I/Library/Developer/CommandLineTools/SDKs/MacOSX.sdk/usr/include/c++/v1"

cd "$RUST_DIR"

# ===========================================================================
# Optional: Audit Rust dependencies for known vulnerabilities
# ===========================================================================
if command -v cargo-audit &> /dev/null; then
    echo "==> Running cargo audit..."
    cargo audit --deny warnings || echo "WARNING: cargo audit found issues (see above)"
else
    echo "  (cargo audit not installed — run 'cargo install cargo-audit' for dependency security checks)"
fi

# ===========================================================================
# Build the cdylib
# ===========================================================================
cargo build --release

# Generate C header with cbindgen
if command -v cbindgen &> /dev/null; then
    echo "==> Generating C header with cbindgen..."
    cbindgen --config cbindgen.toml --crate audio-input-core --output include/audio_input_core.h
else
    echo "WARNING: cbindgen not installed. Run: cargo install cbindgen"
    echo "Using existing header if available."
fi

# Copy the dylib to project root
DYLIB_PATH="$RUST_DIR/target/release/libaudio_input_core.dylib"
if [ -f "$DYLIB_PATH" ]; then
    cp "$DYLIB_PATH" "$SCRIPT_DIR/libaudio_input_core.dylib"

    # Set the install name to absolute path for development.
    install_name_tool -id "$SCRIPT_DIR/libaudio_input_core.dylib" "$SCRIPT_DIR/libaudio_input_core.dylib" 2>/dev/null \
        && codesign -f -s - "$SCRIPT_DIR/libaudio_input_core.dylib" 2>/dev/null \
        || echo "  (install_name_tool skipped — using build path as install name)"

    echo "==> Copied libaudio_input_core.dylib to project root"
else
    echo "ERROR: libaudio_input_core.dylib not found at $DYLIB_PATH"
    exit 1
fi

echo "==> Done! Library: $SCRIPT_DIR/libaudio_input_core.dylib"
echo "==> Header:  $RUST_DIR/include/audio_input_core.h"
