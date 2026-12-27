# lecture-notes

Work in progress. This is a personal learning space for Rust and GUI experiments — nothing here is polished or finished yet.

## What's in here

- `gpui-button-app` — a tiny Rust app built with `gpui-kit`. It opens a window with a single "Click me" button and prints `Button clicked!` to the console each time you click it.

## Building and running

On Windows, this uses the MSVC Rust toolchain (`stable-x86_64-pc-windows-msvc`) and Visual Studio C++ Build Tools:

```powershell
rustup default stable-x86_64-pc-windows-msvc
cd gpui-button-app
cargo build
cargo run
```

More examples and notes may be added as the project grows.

## Speech model comparison

Tested offline on three short clips (`Malayalam`, `English`, `Mixed`) against reference transcripts.
Full transcripts, timings and file sizes are in `C:\dev\test-clips\results.txt` (outside this repo;
no audio is committed here).

| Model | Licence | Size | Result | Limitations |
| --- | --- | --- | --- | --- |
| Whisper small (`ggml-small.bin`, plain) | Apache-2.0 weights / MIT code | 487.60 MB | Good on English (~7.6 s); weak on Malayalam and mixed (~7–9 s) | Hallucinates English words on Malayalam; gets the code-mixed negation wrong |
| `shisheer/whisper-small-malayalam` (GGML f16) | Apache-2.0 | 487.60 MB | Fine on English with `-l en` (~5 s) | In whisper.cpp stops after ~22 tokens on Malayalam/mixed; without `-l en` transliterates English into Malayalam script |
| `vrclc-Whisper-medium-Malayalam` fine-tunes (`acft`, `afct-v2`, GGML q8_0) | Apache-2.0 | 823.37 MB | Complete English (~13–14 s) | Same ~22-token cut-off on Malayalam/mixed in whisper.cpp; larger and slower |
| **AI4Bharat IndicConformer ML** (`OpenVoiceOS-Model-Exports/ai4bharat-indicconformer-ml-onnx`, fp32 ONNX via `ort`) | MIT | 482.07 MB (int8: 137.68 MB) | Full, accurate Malayalam and mixed content (~1.3 s CPU); no cut-off | **Malayalam-only**: writes English in Malayalam script; non-streaming; no punctuation |

Other candidates (`sajilck/whisper-small-malayalam`, `vrclc/Whisper-medium-Malayalam` original weights)
are Apache-2.0 but gated on Hugging Face, so they could not be downloaded without a logged-in account.
The early cut-off of the Malayalam Whisper fine-tunes comes from the whisper.cpp GGML decoding path:
the same `shisheer` weights in Hugging Face transformers decode the whole clip without an early EOS.

### Class language (Record screen)

The Record screen has a **Class language** dropdown with three modes (remembered after restart in `recordings/settings.txt`):

- **Malayalam** — AI4Bharat IndicConformer (fp32 ONNX via `ort`)
- **Malayalam + English** — AI4Bharat IndicConformer (fp32 ONNX via `ort`)
- **English** — Whisper small through `whisper-rs`, with the language explicitly set to `en`

Reason: Whisper small did well on English, while IndicConformer handles Malayalam and mixed speech
accurately but writes English words in Malayalam script.

## Model setup

Model files are large and are **not committed** to git. Keep `models/` and `recordings/` out of git (already in `.gitignore`).

### IndicConformer (Malayalam / Malayalam + English)

The Record app uses the **AI4Bharat IndicConformer (Malayalam) ONNX** model (MIT-licensed export by OpenVoiceOS) for the **Malayalam** and **Malayalam + English** modes.

1. Create the model folder (git-ignored):
   - `models/indicconformer-ml-onnx/` (next to where you run the app / the repo root)

2. Download these files from the Hugging Face repo [`OpenVoiceOS/ai4bharat-indicconformer-ml-onnx`](https://huggingface.co/OpenVoiceOS/ai4bharat-indicconformer-ml-onnx) into that folder:
   - `model.onnx`
   - `model.onnx_data` (external weights, required for fp32)
   - `vocab.txt`
   - `config.json` (optional, for reference)

   Example (PowerShell, from the repo root):
   ```powershell
   mkdir models\indicconformer-ml-onnx -Force
   $base = "https://huggingface.co/OpenVoiceOS/ai4bharat-indicconformer-ml-onnx/resolve/main"
   Invoke-WebRequest "$base/model.onnx" -OutFile models\indicconformer-ml-onnx\model.onnx
   Invoke-WebRequest "$base/model.onnx_data" -OutFile models\indicconformer-ml-onnx\model.onnx_data
   Invoke-WebRequest "$base/vocab.txt" -OutFile models\indicconformer-ml-onnx\vocab.txt
   ```

3. `fbanks_nemo80.bin` is the 80-bin mel filterbank matrix used by the feature extractor (small, committed in `gpui-record-app/`). It must match the NeMo/IndicConformer frontend; the app loads it from the working directory / app folder.

### Whisper small (English)

The **English** mode uses **Whisper small** via `whisper-rs` (whisper.cpp), offline, with language forced to `en`.

1. Create the model folder (git-ignored):
   - `models/whisper/`

2. Download the GGML Whisper small English model (`ggml-small.en.bin`) into that folder. Official source (whisper.cpp / ggerganov):
   - https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin

   Example (PowerShell, from the repo root):
   ```powershell
   mkdir models\whisper -Force
   Invoke-WebRequest "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin" -OutFile models\whisper\ggml-small.en.bin
   ```

   (You can also place `ggml-small.bin` in the same folder; the app will use it if `ggml-small.en.bin` is not present.)

3. Build prerequisites for `whisper-rs` (whisper.cpp): CMake and `libclang` (LLVM) are required by `bindgen`.
   On Windows, install Visual Studio C++ Build Tools and LLVM (`winget install LLVM.LLVM`). If `libclang.dll`
   is not found automatically, set `LIBCLANG_PATH` to the folder containing it, for example:
   ```powershell
   $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
   cargo build
   ```

Notes:
- The app converts recordings to **16 kHz mono** before transcription.
- Transcription runs in a background thread (the window stays responsive) and the transcript is saved next to the WAV as a `.txt` file.
- The selected class language is remembered in `recordings/settings.txt` (local, git-ignored).

## License

MIT - see [LICENSE](LICENSE).
