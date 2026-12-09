# Audio Input for Windows

Native Windows build of [Audio Input](https://github.com/zewenx/audio_input) (egui UI). It reuses the cross-platform
`audio-input-core` Rust library, so it runs the same pipeline as the macOS app: global hotkey → record →
speech-to-text through LiteLLM → LLM polish → paste into the focused app.

## Differences from the macOS app

- One window with the settings, a **Record now** button and the history list; a small overlay appears while recording.
- The hotkey is fixed to `Ctrl+Space`.
- No on-device LLM: the core is built with default features off, so LLM polishing uses a model on your
  LiteLLM server (set **LLM provider** to LiteLLM and pick a model, or switch **Enable LLM** off).

## Build on Windows

Prerequisites:

1. [Rust](https://rustup.rs) with the MSVC toolchain
2. Visual Studio Build Tools with the "Desktop development with C++" workload

```bat
cd windows-app
cargo build --release
target\release\audio-input-windows.exe
```

The `.exe` is self-contained; no separate runtime has to be installed.

## Cross-compile from macOS

```bash
brew install rustup mingw-w64
rustup toolchain install stable --profile minimal
rustup target add x86_64-pc-windows-gnu
cd windows-app
cargo build --release --target x86_64-pc-windows-gnu
# → target/x86_64-pc-windows-gnu/release/audio-input-windows.exe
```

`.cargo/config.toml` pins the mingw linker and a static C runtime for this target. If another Rust installation
(e.g. Homebrew's `rust`) shadows rustup, put rustup's toolchain first on `PATH`:

```bash
PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH" \
  cargo build --release --target x86_64-pc-windows-gnu
```

## Usage

- `Ctrl+Space` toggles recording (global hotkey).
- With **Auto-paste** on, the result is pasted into the focused app; otherwise use **Copy again**.
- **Fetch models** loads the model list from your LiteLLM server into the model fields.
- Settings are saved to `%APPDATA%\audio-input\settings.json` — the same format as the macOS app, so entries such as
  the `vocabulary` array can be copied over.
- The log is written next to the `.exe` (`audio-input.log`), or under `%APPDATA%\audio-input\` when that folder is
  read-only.

First run: allow **Microphone** access when Windows asks.
