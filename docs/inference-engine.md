# Inference engine: ONNX Runtime

Harmonic standardizes on [ONNX Runtime](https://onnxruntime.ai) for on-device models. The
transcription plugin runs Whisper through [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx),
which wraps ONNX Runtime with the Whisper decoding loop, a voice activity detector, and bindings
for Python, Kotlin/Java, Swift, C, and more.

## Why

- **One engine, every platform.** The same runtime and the same `.onnx` files run on Windows,
  macOS, Linux, Android, and iOS. That's what lets Signal Desktop and the mobile forks share a
  plugin's models and behavior.
- **One engine, many models.** Speech recognition, voice detection, translation, and embeddings
  all export to ONNX. Plugins don't each bring their own runtime.
- **Small and native.** No Python is needed on mobile, and the desktop install is about half the
  size of a CTranslate2 install.
- **Verifiable.** Model files are fetched from a fixed source, and their SHA-256 hashes are pinned
  in the plugin (`plugins/transcribe/backend/models.json`). A file that doesn't match is deleted,
  never loaded.

## What we compared

Whisper *small*, int8 where available, 8 CPU threads, the same eight clips (English, Spanish,
French, German, Mandarin, a 30-second message, a noise clip, and a real voice note). Best of two
runs. Windows 11 laptop CPU, with other apps open, so read the numbers relative to each other.

| Engine | Speed (lower is faster) | 30 s clip | Install (env + model) | Notes |
|---|---|---|---|---|
| ONNX Runtime (sherpa-onnx) | 0.57× real time | 10.7 s with VAD chunking | ~150 MB + 375 MB | Fastest on short messages. Greedy decoding only. |
| faster-whisper (CTranslate2), greedy | 0.58× | 7.5 s | ~290 MB + 465 MB | Hallucinates on noise without VAD. |
| faster-whisper, beam search 5 | 0.77× | 11.8 s | same | Slower than greedy, no accuracy gain here. |
| OpenVINO GenAI | 0.55× | 12.6 s | ~360 MB + 245 MB | Strong on Intel; slow first load; no mobile story. |
| whisper.cpp (pywhispercpp) | 1.60× | 18.8 s | ~110 MB + 250 MB | The PyPI build was slow here; native builds are faster. |
| TFLite / LiteRT | — | — | — | Not benchmarked: see below. |

Accuracy was the same across engines on these clips. Greedy decoding on ONNX Runtime matched beam
search on every clip, including the short ones that broke greedy decoding with the *base* model.

### Why not TFLite (LiteRT)

The only multilingual Whisper *small* export for LiteRT
([litert-community/whisper-acft](https://huggingface.co/litert-community/whisper-acft)) uses
fine-tuned weights, fixed 5/10/30-second windows, and greedy decoding, and leaves tokenization
and the decoding loop to the app. Harmonic would have to write and maintain beam search, language
detection, and timestamps itself, on every platform. ONNX Runtime gets all of that from
sherpa-onnx, on the same platforms.

## Details that matter

- **Long messages** are cut at pauses found by Silero VAD (also ONNX), into pieces under Whisper's
  30-second window. Each piece is the original audio, pauses included: splicing speech segments
  together made Whisper merge repeated phrases.
- **Silence and noise** produce no transcript instead of invented text, because VAD finds no speech.
- **Chinese script** is normalized with OpenCC after recognition, since sherpa-onnx has no prompt
  input to steer Whisper's script choice.
