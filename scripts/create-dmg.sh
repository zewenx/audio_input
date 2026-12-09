#!/bin/bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
PROJECT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
DIST_DIR="$PROJECT_DIR/dist"
APP_DIR="$DIST_DIR/AudioInput.app"

echo "=== Audio Input .dmg Installer Builder ==="
echo "Project: $PROJECT_DIR"
echo ""

# =========================================================================
# Step A — Build Rust (release, with correct install name for .app bundle)
# =========================================================================
echo "==> Step A: Building Rust library..."

# build-rust.sh is a child process, so its exports do not reach the re-link in
# step A.1. Source the same flags here; with different ones Cargo would rebuild
# every dependency in step A.1.
source "$SCRIPT_DIR/rust-env.sh"

# First, run the normal build
"$PROJECT_DIR/build-rust.sh"

# Now re-link ONLY the audio-input-core cdylib with the correct install name.
# We use `cargo rustc` which passes flags only to the specified crate's
# final compilation — NOT to build scripts (which are executables and
# would reject -install_name).
echo "==> Step A.1: Re-linking cdylib with @executable_path install name..."
cd "$PROJECT_DIR/audio-input-core"
touch src/lib.rs  # force cargo to re-link
cargo rustc --release --lib -- \
    -C link-arg=-install_name \
    -C link-arg=@executable_path/../Frameworks/libaudio_input_core.dylib

# Copy the re-linked dylib to project root (overwriting the one build-rust.sh placed)
RELINKED_DYLIB="$PROJECT_DIR/audio-input-core/target/release/libaudio_input_core.dylib"
if [ -f "$RELINKED_DYLIB" ]; then
    cp "$RELINKED_DYLIB" "$PROJECT_DIR/libaudio_input_core.dylib"
    echo "  Copied re-linked dylib to project root"
else
    echo "ERROR: Re-linked dylib not found at $RELINKED_DYLIB"
    exit 1
fi

echo ""

# =========================================================================
# Step B — Build Swift (release)
# =========================================================================
echo "==> Step B: Building Swift (release)..."

cd "$PROJECT_DIR"

# The executable records the dylib's install name at link time. Step A.1 just
# changed it (absolute path -> @executable_path), so force a relink — SPM's
# cache doesn't notice install_name_tool-only changes to the dylib.
rm -f .build/release/AudioInput

# SwiftUI's macros ship with Xcode, not with the Command Line Tools, so build
# with Xcode's toolchain when it is installed. Step A is already done, so the
# Rust build keeps the selected developer directory.
if [ -z "${DEVELOPER_DIR:-}" ] && [ -d /Applications/Xcode.app/Contents/Developer ]; then
    export DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
fi

swift build -c release

echo ""

# =========================================================================
# Step C — Assemble .app bundle
# =========================================================================
echo "==> Step C: Assembling AudioInput.app bundle..."

# Clean previous build
rm -rf "$APP_DIR"

# Create directory structure
mkdir -p "$APP_DIR/Contents/MacOS"
mkdir -p "$APP_DIR/Contents/Frameworks"
mkdir -p "$APP_DIR/Contents/Resources"

# Copy executable
EXECUTABLE="$PROJECT_DIR/.build/release/AudioInput"
if [ ! -f "$EXECUTABLE" ]; then
    echo "ERROR: Executable not found at $EXECUTABLE"
    exit 1
fi
cp "$EXECUTABLE" "$APP_DIR/Contents/MacOS/AudioInput"

# Copy dylib into Frameworks/
DYLIB="$PROJECT_DIR/libaudio_input_core.dylib"
if [ ! -f "$DYLIB" ]; then
    echo "ERROR: libaudio_input_core.dylib not found at $DYLIB"
    exit 1
fi
cp "$DYLIB" "$APP_DIR/Contents/Frameworks/libaudio_input_core.dylib"

# Copy SPM resource bundle (contains all UI assets the app loads via Bundle.module)
RESOURCE_BUNDLE="$PROJECT_DIR/.build/release/AudioInput_AudioInput.bundle"
if [ -d "$RESOURCE_BUNDLE" ]; then
    cp -R "$RESOURCE_BUNDLE" "$APP_DIR/Contents/Resources/AudioInput_AudioInput.bundle"
    echo "  Copied SPM resource bundle"
else
    echo "WARNING: SPM resource bundle not found at $RESOURCE_BUNDLE"
fi

# Copy AppIcon.icns to Resources/ root (macOS Finder reads it from here)
ICON="$PROJECT_DIR/Sources/AudioInput/Resources/AppIcon.icns"
if [ -f "$ICON" ]; then
    cp "$ICON" "$APP_DIR/Contents/Resources/AppIcon.icns"
    echo "  Copied AppIcon.icns"
else
    echo "WARNING: AppIcon.icns not found at $ICON"
fi

# =========================================================================
# Verify no missing dependencies
# =========================================================================
echo ""
echo "==> Verifying dynamic library dependencies..."

check_deps() {
    local binary="$1"
    local label="$2"
    local bad_deps

    bad_deps=$(otool -L "$binary" | tail -n +2 | awk '{print $1}' | grep -v -E '^(@executable_path/|/System/Library/|/usr/lib/)' || true)

    if [ -n "$bad_deps" ]; then
        echo "ERROR: $label has non-system/non-bundled dependencies:"
        echo "$bad_deps"
        exit 1
    fi
    echo "  $label: OK (all deps are system or @executable_path)"
}

check_deps "$APP_DIR/Contents/MacOS/AudioInput" "AudioInput executable"
check_deps "$APP_DIR/Contents/Frameworks/libaudio_input_core.dylib" "libaudio_input_core.dylib"

echo ""

# =========================================================================
# Step D — Write Info.plist
# =========================================================================
echo "==> Step D: Writing Info.plist..."

cat > "$APP_DIR/Contents/Info.plist" << 'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>AudioInput</string>
    <key>CFBundleIdentifier</key>
    <string>io.github.zewenx.audio-input</string>
    <key>CFBundleName</key>
    <string>Audio Input</string>
    <key>CFBundleDisplayName</key>
    <string>Audio Input</string>
    <key>CFBundleShortVersionString</key>
    <string>0.1.0</string>
    <key>CFBundleVersion</key>
    <string>1</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleIconFile</key>
    <string>AppIcon</string>
    <key>LSMinimumSystemVersion</key>
    <string>14.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>Audio Input needs microphone access to record your voice and transcribe it into text.</string>
    <key>NSAccessibilityUsageDescription</key>
    <string>Audio Input needs accessibility access to capture keyboard shortcuts and paste text into other applications.</string>
</dict>
</plist>
PLIST

echo "  Info.plist written"
echo ""

# =========================================================================
# Step E — Ad-hoc codesign
# =========================================================================
echo "==> Step E: Codesigning..."

# Export SIGN_IDENTITY (a SHA-1 fingerprint or name from
# `security find-identity -v -p codesigning`) to sign with a stable Developer
# identity. macOS keys the Accessibility / microphone grants to the signing
# identity, so they survive rebuilds; ad-hoc ("-") signatures change on every
# build and silently drop those permissions.
SIGN_IDENTITY="${SIGN_IDENTITY:--}"
if [ "$SIGN_IDENTITY" != "-" ] \
    && security find-identity -v -p codesigning | grep -q "$SIGN_IDENTITY"; then
    codesign --force --sign "$SIGN_IDENTITY" --deep "$APP_DIR"
    echo "  Codesigned with $SIGN_IDENTITY"
else
    codesign --force --sign - --deep "$APP_DIR"
    echo "  WARNING: signing identity not found — ad-hoc signed (TCC grants won't survive updates)"
fi
echo ""

# =========================================================================
# Step F — Create .dmg
# =========================================================================
echo "==> Step F: Creating .dmg..."

DMG_PATH="$DIST_DIR/AudioInput.dmg"
hdiutil create -volname "Audio Input" -srcfolder "$APP_DIR" -ov -format UDZO "$DMG_PATH"

echo ""
echo "=== Done! ==="
echo "  App:  $APP_DIR"
echo "  DMG:  $DMG_PATH"
echo ""
echo "To install: open $DMG_PATH and drag AudioInput.app to /Applications"
