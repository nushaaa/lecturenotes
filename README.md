# lecture-notes

Work in progress. This is a personal learning space for Rust and GUI experiments â€” nothing here is polished or finished yet.

## What's in here

- `gpui-button-app` â€” a tiny Rust app built with `gpui-kit`. It opens a window with a single "Click me" button and prints `Button clicked!` to the console each time you click it.
- `gpui-record-app` â€” offline lecture recorder and notes app (Record + Notes tabs). Records the microphone to a local WAV, transcribes it in the background, and lets you read, edit, copy, and export saved transcripts.

## Building and running

### Prerequisites on a fresh Windows machine

1. **Rust (MSVC toolchain)** and **Visual Studio C++ Build Tools** with the *Desktop development with C++* workload:
   ```powershell
   rustup default stable-x86_64-pc-windows-msvc
   ```
2. **CMake** â€” needed by `whisper-rs` (whisper.cpp):
   ```powershell
   winget install Kitware.CMake
   ```
3. **Git on `PATH`** â€” whisper.cpp's build script invokes `git`. Install Git for Windows (or ensure `C:\Program Files\Git\cmd` is in your `PATH`) and open a **new** PowerShell window so the change takes effect:
   ```powershell
   winget install Git.Git
   ```
4. **Python with `libclang==18.1.1`** â€” `bindgen` (used by `whisper-rs`) needs `libclang.dll`:
   ```powershell
   winget install Python.Python.3.13
   python -m pip install libclang==18.1.1
   ```
   Point `LIBCLANG_PATH` at the folder containing `libclang.dll` (adjust the Python version in the path):
   ```powershell
   $env:LIBCLANG_PATH = "$env:LOCALAPPDATA\Programs\Python\Python313\Lib\site-packages\clang\native"
   ```
   **Use `libclang==18.1.1`** (or LLVM 18's `libclang.dll`). Newer libclang versions (19+) fail while generating the whisper.cpp bindings with `E0080`, so do not upgrade to them.

### Run the apps

Build and run from the app folder so it finds its local `models/`, `recordings/`, and `fbanks_nemo80.bin`:

```powershell
cd gpui-record-app
$env:LIBCLANG_PATH = "$env:LOCALAPPDATA\Programs\Python\Python313\Lib\site-packages\clang\native"
cargo build
cargo run
```

(For the small starter demo: `cd gpui-button-app; cargo build; cargo run`.)

More examples and notes may be added as the project grows.

## Speech model comparison

Tested offline on three short clips (`Malayalam`, `English`, `Mixed`) against reference transcripts.
Full transcripts, timings and file sizes are in `C:\dev\test-clips\results.txt` (outside this repo;
no audio is committed here).

| Model | Licence | Size | Result | Limitations |
| --- | --- | --- | --- | --- |
| Whisper small (`ggml-small.bin`, plain) | Apache-2.0 weights / MIT code | 487.60 MB | Good on English (~7.6 s); weak on Malayalam and mixed (~7â€“9 s) | Hallucinates English words on Malayalam; gets the code-mixed negation wrong |
| `shisheer/whisper-small-malayalam` (GGML f16) | Apache-2.0 | 487.60 MB | Fine on English with `-l en` (~5 s) | In whisper.cpp stops after ~22 tokens on Malayalam/mixed; without `-l en` transliterates English into Malayalam script |
| `vrclc-Whisper-medium-Malayalam` fine-tunes (`acft`, `afct-v2`, GGML q8_0) | Apache-2.0 | 823.37 MB | Complete English (~13â€“14 s) | Same ~22-token cut-off on Malayalam/mixed in whisper.cpp; larger and slower |
| **AI4Bharat IndicConformer ML** (`OpenVoiceOS-Model-Exports/ai4bharat-indicconformer-ml-onnx`, fp32 ONNX via `ort`) | MIT | 482.07 MB (int8: 137.68 MB) | Full, accurate Malayalam and mixed content (~1.3 s CPU); no cut-off | **Malayalam-only**: writes English in Malayalam script; non-streaming; no punctuation |

Other candidates (`sajilck/whisper-small-malayalam`, `vrclc/Whisper-medium-Malayalam` original weights)
are Apache-2.0 but gated on Hugging Face, so they could not be downloaded without a logged-in account.
The early cut-off of the Malayalam Whisper fine-tunes comes from the whisper.cpp GGML decoding path:
the same `shisheer` weights in Hugging Face transformers decode the whole clip without an early EOS.

## Settings

The **Settings** tab stores choices in `settings.txt` (next to the app working directory) so they
survive restart. The Record screen shows the active settings read from that file.

- **Speech model** - `IndicConformer fp32 (AI4Bharat)`, `IndicConformer int8 (AI4Bharat)`, or
  `Whisper small`. This changes which model file/engine is loaded for transcription.
  Models that do not support the chosen language (or have no compatible model file on disk) are
  shown dimmed and cannot be selected.
- **Class language** - `Malayalam`, `Malayalam + English`, or `English`. This changes the
  transcription language/behavior (Whisper gets `ml`, auto-detect, or `en`; IndicConformer is used
  for Malayalam/mixed). Choosing `English` switches the model to Whisper small because IndicConformer
  is Malayalam-only (provided a Whisper model file for English is installed).

**Whisper small language compatibility:** `ggml-small.en.bin` is **English-only** and is never used
for Malayalam or Malayalam + English classes. `Whisper small` is only selectable for **Malayalam** or
**Malayalam + English** when the multilingual **`ggml-small.bin`** is present in `models/whisper/`.
With only `ggml-small.en.bin` installed, Whisper small is selectable only when the class language is
**English** (for Malayalam/mixed, use IndicConformer or download `ggml-small.bin`). Transcription also
enforces this at runtime, so even a hand-edited `settings.txt` cannot run an `.en` model on non-English
audio.
- **Microphone** — pick a specific input device or `System default`. The chosen device is used when
  recording starts.
- **Notes folder** — folder where new `.wav`/`.txt` files are saved. The Notes screen reads from the
  same folder, and exports go to `<notes folder>/exports/`.

Reason for the model/language split: Whisper small did well on English, while IndicConformer handles
Malayalam and mixed speech accurately but is Malayalam-only. In `Malayalam + English` mode with
IndicConformer, English words appear transliterated in Malayalam script (not Latin script), and
output has no punctuation.

## Model setup

Model files are large and are **not committed** to git. Keep `models/` and `recordings/` out of git (already in `.gitignore`). The examples below assume you run the app from `gpui-record-app` (i.e. `cd gpui-record-app` first); the app looks for `models/` and `recordings/` relative to the working directory.

### IndicConformer (Malayalam / Malayalam + English)

The Record app uses the **AI4Bharat IndicConformer (Malayalam) ONNX** model (MIT-licensed export by OpenVoiceOS) for the **Malayalam** and **Malayalam + English** modes.

1. Create the model folder (git-ignored):
   - `gpui-record-app\models\indicconformer-ml-onnx\`

2. Download these files from the Hugging Face repo [`OpenVoiceOS/ai4bharat-indicconformer-ml-onnx`](https://huggingface.co/OpenVoiceOS/ai4bharat-indicconformer-ml-onnx) into that folder:
   - `model.onnx`
   - `model.onnx_data` (external weights, required for fp32)
   - `vocab.txt`
   - `config.json` (optional, for reference)

   Example (PowerShell, from `gpui-record-app`):
   ```powershell
   mkdir models\indicconformer-ml-onnx -Force
   $base = "https://huggingface.co/OpenVoiceOS/ai4bharat-indicconformer-ml-onnx/resolve/main"
   Invoke-WebRequest "$base/model.onnx" -OutFile models\indicconformer-ml-onnx\model.onnx
   Invoke-WebRequest "$base/model.onnx_data" -OutFile models\indicconformer-ml-onnx\model.onnx_data
   Invoke-WebRequest "$base/vocab.txt" -OutFile models\indicconformer-ml-onnx\vocab.txt
   ```

3. `fbanks_nemo80.bin` is the 80-bin mel filterbank matrix used by the feature extractor (small, committed in `gpui-record-app/`). It must match the NeMo/IndicConformer frontend; the app loads it from the working directory / app folder.

### Whisper small (English, or multilingual `ggml-small.bin`)

When **Whisper small** is selected, the app runs it via `whisper-rs` (whisper.cpp) offline with language
`en` (English), `ml` (Malayalam), or auto-detect (Malayalam + English).

Model file requirements (enforced in Settings and during transcription):
- **English** class language: `ggml-small.en.bin` (preferred) or multilingual `ggml-small.bin`.
- **Malayalam / Malayalam + English** class language: multilingual **`ggml-small.bin` only**.
  `ggml-small.en.bin` is English-only and is never selected for these languages.

1. Create the model folder (git-ignored):
   - `gpui-record-app\models\whisper\`

2. Download the GGML Whisper model(s) you need into that folder from whisper.cpp / ggerganov:
   - English-only: https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin
   - Multilingual (all languages): https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin

   Example (PowerShell, from `gpui-record-app`):
   ```powershell
   mkdir models\whisper -Force
   Invoke-WebRequest "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin" -OutFile models\whisper\ggml-small.en.bin
   # Required to use Whisper small for Malayalam or Malayalam + English:
   Invoke-WebRequest "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin" -OutFile models\whisper\ggml-small.bin
   ```

3. Building `whisper-rs` needs the CMake, Git, and `libclang==18.1.1` prerequisites listed under [Prerequisites on a fresh Windows machine](#prerequisites-on-a-fresh-windows-machine).

## Notes screen

Use the **Notes** tab in the top bar to manage past recordings (newest first):

- Select a recording to read and edit its transcript.
- **Save** (also done automatically when switching recordings or tabs) writes edits back to the
  `.txt` file next to the WAV, so notes persist after restarting the app.
- **Copy** puts the current transcript on the clipboard.
- **Export .txt** / **Export .md** write a copy into `<notes folder>/exports/` (default
  `recordings/exports/`; the `.md` file includes a `# <recording>` heading).

Notes:
- The app converts recordings to **16 kHz mono** before transcription.
- Transcription runs in a background thread (the window stays responsive) and the transcript is saved next to the WAV as a `.txt` file.
- Settings are remembered in `settings.txt` (local, git-ignored). Old `recordings/settings.txt` language values are migrated automatically.

## License

MIT - see [LICENSE](LICENSE).



