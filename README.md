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

### Planned Settings

Settings will offer three modes:

- **Malayalam** — AI4Bharat IndicConformer (fp32 ONNX via `ort`)
- **Malayalam + English** — AI4Bharat IndicConformer (fp32 ONNX via `ort`)
- **English** — Whisper small through `whisper-rs`, with the language explicitly set to `en`

Reason: Whisper small did well on English, while IndicConformer handles Malayalam and mixed speech
accurately but writes English words in Malayalam script.

## License

MIT — see [LICENSE](LICENSE).
