<p align="center">
  <img src="assets/icon-512.png" alt="Audio Input" width="128" height="128">
</p>

<h1 align="center">Audio Input</h1>

<p align="center"><b>Press a hotkey. Talk. Get text.</b></p>

<p align="center">Voice dictation for macOS and Windows: speech-to-text through your own LiteLLM server, optional LLM cleanup, pasted straight into the app you are working in.</p>

---

## How it works

1. **Press the hotkey** (`Ctrl+Space` by default) anywhere in the system. A floating overlay shows the live microphone level while you speak.
2. **Press it again to stop.** Leading and trailing silence is trimmed, and the speech is sent to a speech-to-text model through your LiteLLM server.
3. **Optional cleanup.** An LLM turns the raw transcript into a clean prompt or polished text — either a model on your LiteLLM server or an on-device model (macOS).
4. **Paste.** The result lands in the app you were using. Every recording is kept in a local history.

## Features

- **System-wide hotkey** — `Ctrl+Space` by default; pick another combo, switch to push-to-talk, or double-tap Control (macOS).
- **Live recording overlay** with a real-time level meter.
- **Speech-to-text through LiteLLM** — any model behind an OpenAI-compatible `/audio/transcriptions` endpoint. The audio goes to the server you configure, `localhost` by default.
- **LLM polishing** with ready-made prompt modes — Clean, Technical, Formal, Casual, Code, Verbatim — or your own system prompt. Raw mode skips the LLM entirely.
- **Two LLM backends** — a model served by your LiteLLM server, or an on-device GGUF model through llama.cpp with Metal acceleration (macOS only).
- **Custom vocabulary** — names, jargon and technical terms are passed to both the transcriber and the LLM so they come out right.
- **Flexible pasting** — `⌘V`, `⌘⇧V`, `Shift+Insert` or typing the text out, with an optional Enter at the end.
- **Local history** — re-process or delete past recordings; raw audio is removed after 48 hours.
- **Menu-bar app** (macOS) with light/dark themes and accent colours, plus a native Windows build (egui) that shares the same Rust core and settings format.

## Requirements

- **macOS 14 or later** (developed on Apple Silicon) or **Windows 10/11 x64**.
- A **[LiteLLM](https://github.com/BerriAI/litellm) proxy** with a speech-to-text model. Audio Input speaks to an OpenAI-compatible `/audio/transcriptions` endpoint; LiteLLM lets you choose the backend (Whisper, faster-whisper, …).
- To build it yourself: **Rust** (stable) and, on macOS, **Xcode**.

## Download

Pre-built binaries are attached to the [latest release](https://github.com/zewenx/audio_input/releases/latest):

| File | For |
| --- | --- |
| `AudioInput.dmg` | macOS 14 or later, Apple Silicon |
| `audio-input-windows.exe` | Windows 10/11, 64-bit — a single portable executable, no installer |
| `SHA256SUMS` | Checksums for the files above |

The macOS app is **ad-hoc signed and not notarized**, so Gatekeeper refuses the first launch. Approve it once under **System Settings → Privacy & Security** ("AudioInput was blocked … **Open Anyway**"), or drop the quarantine flag from Terminal:

```bash
xattr -dr com.apple.quarantine /Applications/AudioInput.app
```

Because the signature is ad-hoc, macOS also re-asks for **Microphone** and **Accessibility** permission whenever you replace the app with a newer build.

## Build and run — macOS

```bash
git clone https://github.com/zewenx/audio_input.git
cd audio_input

# 1. Rust core → libaudio_input_core.dylib in the repository root
./build-rust.sh

# 2. Swift app
swift build

# 3. Run
open .build/debug/AudioInput
```

The first build compiles llama.cpp and takes a few minutes; later builds are incremental.

macOS asks for **Microphone** access on first use. Also grant **Accessibility** (System Settings → Privacy & Security → Accessibility) — without it the global hotkey and pasting into other apps do not work.

To build a self-contained `AudioInput.app` and a `dist/AudioInput.dmg`, run `scripts/create-dmg.sh`.

<details>
<summary><b>Troubleshooting:</b> <code>swift build</code> fails with <code>external macro implementation type 'SwiftUIMacros.StateMacro' could not be found</code></summary>

The active developer directory is the stand-alone Command Line Tools, which do not ship the SwiftUI macro plugin. Select the full Xcode toolchain:

```bash
sudo xcode-select -s /Applications/Xcode.app/Contents/Developer
# or, for a single command:
DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer swift build
```

</details>

## Build and run — Windows

On Windows, with [Rust](https://rustup.rs) (MSVC toolchain) and the Visual Studio Build Tools ("Desktop development with C++" workload):

```bat
cd windows-app
cargo build --release
target\release\audio-input-windows.exe
```

The Windows build uses the same Rust core without the on-device model, so LLM polishing needs a model on your LiteLLM server. Cross-compiling from macOS and further details are in [windows-app/README.md](windows-app/README.md).

## Settings

Open the settings window from the menu-bar icon (macOS), or use the main window (Windows).

| Setting | Default | Notes |
| --- | --- | --- |
| Speech-to-text model | `whisper-1` | Model name as registered in LiteLLM |
| LiteLLM server URL | `http://localhost:4000` | With or without `/v1` |
| API key | *(empty)* | Optional; sent as a `Bearer` token |
| Language | `en` | ISO 639-1 code |
| LLM | on, mode `Clean` | Turn off, or pick `Raw`, to use the transcript as-is |
| LLM provider | on-device `qwen3-4b-instruct-q4km` | Or a model on your LiteLLM server (set the LLM model name) |
| Paste | `⌘V` after 100 ms | Auto-paste on; optional Enter at the end |
| Hotkey | `Ctrl+Space`, toggle mode | macOS only — fixed on Windows |
| Vocabulary | *(empty)* | Terms to favour when transcribing and polishing |

The on-device model is downloaded from Hugging Face the first time you select it in **Settings → LLM** (`qwen3-4b` is 2.7 GB; smaller 1.5B and 3B variants are available). To use a model on your LiteLLM server instead, set the provider to LiteLLM and enter its model name — polishing stays enabled only if a model is set.

## Data and privacy

Settings, history and downloaded models stay on your machine:

```
~/Library/Application Support/io.github.zewenx.audio-input/   macOS
%APPDATA%\audio-input\                                        Windows
├── settings.json      settings, including the API key (owner-only permissions on macOS)
├── audio-input.db     history (SQLite)
├── audio/             raw recordings (.wav), deleted after 48 hours
└── models/llm/        on-device GGUF models (macOS)
```

Audio is sent only to the speech-to-text endpoint you configure, and transcripts only to the LLM you configure. Recordings can be deleted at any time from the History tab.

Audio Input was previously released as **Phemy**. It keeps its data in a new directory and does not migrate a Phemy installation.

## Project layout

```
audio-input-core/   Rust core: audio capture, silence trimming, transcription, LLM, pasting, history — exposed through a C FFI
Sources/AudioInput/ SwiftUI app for macOS
windows-app/        egui app for Windows
scripts/            icon generation, .dmg packaging, vocabulary import
assets/             icon sources (SVG)
```

## Development

- **Tests** — `cd audio-input-core && cargo test`
- **C header** — `audio-input-core/include/audio_input_core.h` is generated by [cbindgen](https://github.com/eqrue/cbindgen) during `cargo build`; the Swift module map reads it.
- **Icons** — edit the SVG masters in `assets/`, then run `python3 scripts/build-icons.py` (needs `rsvg-convert`, e.g. `brew install librsvg`).
- **Vocabulary** — `scripts/import_glossary.py glossary.md` merges the bold terms of a markdown glossary into the vocabulary.

## License

[MIT](LICENSE). Audio Input is based on [Phemy](https://github.com/HyperNoodlez/phemy) by Lab.gargé — thank you for open-sourcing it.
