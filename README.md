# Lecture Notes

A small Windows desktop app for recording a lecture, transcribing it offline, and keeping the transcript as editable notes. Built with Rust and [GPUI](https://gpui.rs).

## What the app does

- **Record** (Record tab): choose a microphone (or system default), see a live input level meter and running timer, then start/stop recording. Audio is captured locally with `cpal` and saved as a 16-bit mono WAV under the notes folder (default `recordings/`, filename like `recording-<unix-timestamp>.wav`).
- **Transcribe after recording**: when you stop, the WAV is converted to 16 kHz mono and transcribed on a background thread (the UI stays responsive and shows chunk progress). The transcript is saved as a `.txt` file next to the WAV and shown on the Record screen.
- **Long recordings**: audio is split into ~15-25 second chunks. The splitter prefers the longest real silence (>= 300 ms) inside that window; if there is no real silence, it makes a hard cut with a small overlap and removes duplicated words when joining the chunk transcripts.
- **Notes** (Notes tab): lists saved recordings newest-first, loads the matching `.txt` transcript, and lets you edit, save, copy to clipboard, or export the current note as `.txt` or `.md` (exports go to `<notes folder>/exports/`).
- **Settings** (Settings tab): pick speech model, class language, microphone, and notes folder. Settings are saved to `settings.txt` and restored on restart (the app also migrates an old `recordings/settings.txt` language setting).

## Language and model choice

The app supports three class-language modes:

| Class language | Engine used | Notes |
|---|---|---|
| English | Whisper small (`whisper-rs` / whisper.cpp GGML), forced to `en` | Offline. Requires a local Whisper model file. |
| Malayalam | AI4Bharat IndicConformer (ONNX via `ort`) | Offline. CTC decode, no punctuation. |
| Malayalam + English | AI4Bharat IndicConformer (ONNX via `ort`) | Mixed speech is handled by IndicConformer; English words are rendered in Malayalam script (transliteration), not Latin text. |

Model selection is constrained by language: **Whisper small is English-only**. For Malayalam and Malayalam + English the app uses IndicConformer (fp32 or int8). The Settings screen disables incompatible choices.

### Why these models

I compared candidates on the same three local clips (Malayalam, English, Malayalam+English), converted to 16 kHz mono WAV, using the same machine. Full notes are in `C:\dev\test-clips\results.txt` (local benchmark log, not in this repo).

| Model | License | Malayalam (22.8s) | English (24.7s) | Mixed (20.0s) | Notes |
|---|---|---:|---:|---:|---|
| `ggml-small.bin` (Whisper small, plain) | MIT / Apache-2.0 weights (see upstream) | 51.96s, wrong language/output (`[INAUDIBLE]`) | 6.08s, good English | 58.69s, not a usable mixed transcript | Good for English; unusable for these Malayalam/mixed clips. |
| `sajilck/whisper-small-malayalam` (Whisper small fine-tune) | Apache-2.0 | 4.18s, good Malayalam | 5.54s, but transliterated to Malayalam script | 6.06s, Malayalam parts OK, English transliterated | Malayalam-specialized; not suitable for English/mixed Latin output. |
| AI4Bharat IndicConformer-Malayalam (ONNX, selected for Malayalam/mixed) | MIT | 3.64s, good Malayalam | n/a (not selected for English) | 3.09s, Malayalam OK, English in Malayalam script | Fast/local ONNX; selected for Malayalam and Malayalam+English modes. |

Based on this, the app uses **IndicConformer** for Malayalam and Malayalam+English, and **Whisper small (English model, `en`)** for English. (A larger gated Malayalam Whisper model was also evaluated locally but is not used because it required gated access.)

## Install and run from scratch (Windows)

These steps assume a fresh Windows machine.

### 1. Install prerequisites

1. **Rust (MSVC toolchain)** and **Visual Studio C++ Build Tools** (Desktop development with C++ workload):
   ```powershell
   winget install Rustlang.Rustup
   rustup default stable-x86_64-pc-windows-msvc
   ```
   Install Visual Studio Build Tools from Microsoft and select the **Desktop development with C++** workload.

2. **CMake** (needed by `whisper-rs` / whisper.cpp build):
   ```powershell
   winget install Kitware.CMake
   ```

3. **Git** (whisper.cpp build scripts invoke `git`):
   ```powershell
   winget install Git.Git
   ```
   Open a new PowerShell window after installing so `git` is on `PATH`.

4. **LLVM/Clang (libclang) for bindgen**. `whisper-rs` uses bindgen and needs `libclang.dll`. If you have Python installed, one easy option is:
   ```powershell
   python -m pip install "libclang==18.1.1"
   ```
   Then point `LIBCLANG_PATH` at the folder containing `libclang.dll` (example below). Newer libclang packages may fail to parse whisper headers on this setup.

### 2. Get the code

```powershell
git clone https://github.com/nushaaa/lecturenotes.git
cd lecturenotes\gpui-record-app
```

> Run the app from the `gpui-record-app` directory. The app looks for `models/`, `recordings/`, `settings.txt`, and `fbanks_nemo80.bin` relative to the current working directory.

### 3. Download models

Create the model folders:

```powershell
mkdir models\whisper -Force
mkdir models\indicconformer-ml-onnx -Force
```

**Whisper small (English mode):** download `ggml-small.en.bin` from the whisper.cpp Hugging Face repo and place it at:

```text
gpui-record-app\models\whisper\ggml-small.en.bin
```

Example:

```powershell
Invoke-WebRequest -Uri "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin" -OutFile "models\whisper\ggml-small.en.bin"
```

**IndicConformer (Malayalam / Malayalam+English):** download the ONNX export files from `OpenVoiceOS-Model-Exports/ai4bharat-indicconformer-ml-onnx` and place them in:

```text
gpui-record-app\models\indicconformer-ml-onnx\
```

Required files:

- `model.onnx` (fp32, default)
- `model.onnx_data` (required by the fp32 model)
- `vocab.txt`

Optional:

- `model.int8.onnx` (smaller/faster int8 option selectable in Settings)

`fbanks_nemo80.bin` is already included in `gpui-record-app/`.

### 4. Build and run

In PowerShell, from `gpui-record-app`:

```powershell
$env:LIBCLANG_PATH = "C:\Users\<you>\AppData\Local\Programs\Python\Python313\Lib\site-packages\clang\native"
cargo run
```

Adjust `LIBCLANG_PATH` to the directory that contains `libclang.dll` on your machine.

To run tests:

```powershell
$env:LIBCLANG_PATH = "C:\Users\<you>\AppData\Local\Programs\Python\Python313\Lib\site-packages\clang\native"
cargo test
```

## What doesn't work yet / limitations

- **Mixed Malayalam + English output is not Latin-mixed text.** IndicConformer is used for the Malayalam+English mode; English words are transcribed into Malayalam script (transliteration). Whisper is intentionally not used for mixed mode.
- **Whisper is English-only in this app.** The Settings/UI and validation block Whisper for Malayalam and Malayalam+English.
- **No punctuation/capitalization from IndicConformer.** IndicConformer decoding is greedy CTC over the bundled vocab.
- **No live/streaming transcription.** Recording is transcribed after you press Stop.
- **No speaker diarization, timestamps, or subtitles.**
- **Model files are not bundled.** You must download the Whisper/IndicConformer model files manually.
- **Local/offline only, Windows-focused setup.** The code is Rust/cross-platform in parts, but install/build instructions and testing here are for Windows.
- **Transcription quality depends on audio/model.** Background noise, far microphones, and long pauses can reduce accuracy.
- **Build is heavy.** First build compiles GPUI/whisper dependencies and requires CMake + MSVC C++ tools + libclang.

## AI use

Tools used: **OpenCode** (coding agent; mostly with the Big Pickle model, briefly Nemotron 3.5 Lightning) and **Claude** (guidance, prompts, troubleshooting).

### Where AI helped

- Setting up Rust and GPUI on Windows.
- Comparing speech models on my own clips and iterating on a side-by-side test setup.
- Diagnosing a case where a Malayalam Whisper model cut off in whisper.cpp but not in Python (helped narrow down the integration issue).
- Finding/switching to AI4Bharat IndicConformer for Malayalam and Malayalam+English when Whisper fine-tunes were not a good fit for the mixed-script requirement.
- Getting the initial transcription working as a separate module after an earlier model attempt failed.
- Building the Record, Notes, and Settings screens.
- Tracing a Whisper build error to a libclang version clash.
- Restyling the screens to make them easier to read.

### Where AI got things wrong / needed correction

- OpenCode switched to the GNU Rust toolchain when the MSVC linker was missing; I switched back to the MSVC toolchain after installing Visual Studio Build Tools.
- Claude suggested a model that turned out to be gated (required login/access), so it could not be used as the default downloadable path.
- An early model test used automatic language detection, so it did not actually test the intended Malayalam setting; I had to rerun with the language set explicitly.
- The first recording UI was too simple and missed required features (device choice, timer, input level), so I had to specify the requirements more clearly and rework it.
- The AI initially put transcription code directly into the main screen; I asked for it to be separated into its own module.
- A 5-minute transcription test exposed that the app was reloading ONNX Runtime and the model for every transcription; this was fixed by loading/reusing them once.
- AI-generated UI changes also needed manual review for readability and for Malayalam text display.

## Project layout

```text
.
├── README.md
├── gpui-record-app/
│   ├── Cargo.toml
│   ├── fbanks_nemo80.bin
│   └── src/
│       ├── main.rs        # Record/Settings screens, app shell, WAV recording
│       ├── notes.rs       # Notes list/edit/save/copy/export
│       ├── transcribe.rs  # WAV loading, chunking, IndicConformer + Whisper transcription
│       ├── settings.rs    # settings load/save/validation and model selection
│       └── theme.rs       # shared light-theme colors/styles
└── models/                # local model files (gitignored)
```

## License

MIT (see `LICENSE`).
