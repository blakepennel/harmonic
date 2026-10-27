# Voice Message Transcription

Read voice messages instead of listening. A **Transcribe** button appears under voice messages
in Signal Desktop, and the transcript shows in place. It can also transcribe automatically as
messages scroll into view.

## How it works

Speech recognition runs on this computer. Audio is read through Signal's own attachment
protocol, decoded in memory, and never written to disk or sent anywhere, unless you choose an
online service (below).

The model you pick is downloaded once from
[huggingface.co/csukuangfj](https://huggingface.co/csukuangfj) on first use, and checked against
the SHA-256 hashes in [`backend/models.json`](backend/models.json). Files that don't match are
deleted. After that, it works offline.

| Model | Download | Notes |
|---|---|---|
| Tiny | 105 MB | Fastest, rough |
| Base | 160 MB | Fast, decent |
| Small | 375 MB | Default: balanced |
| Distil Small (English) | 300 MB | English only |
| Medium | 945 MB | Accurate, slow |
| Large v3 Turbo | 1 GB | Best, slowest |

## Data it touches

| What | Why | Where it goes |
|---|---|---|
| Whether a message is incoming | "Transcribe automatically: Received" | Stays in Signal's window |
| Voice message audio | To transcribe it | Memory of the plugin's helper process, then discarded |
| Transcripts, if "Remember transcripts" is on | So they appear instantly next time | Harmonic's encrypted store (AES-256-GCM, key in the OS keystore) |

Turning off "Remember transcripts" deletes what was saved. Unless you choose an online
service, nothing is sent over the network except the one-time model download.

## Online service (optional)

"Where to transcribe → Online service" sends voice messages to an OpenAI-compatible
speech-to-text API you choose, such as your own server. Nothing is sent until you allow that
exact server in Harmonic's consent dialog, and you can revoke it in Settings → Plugins. The API
key is kept in Harmonic's encrypted secrets store. Transcripts from a service are marked with
its address.

## Tested on

Signal Desktop 8.32, Windows 11.

## Credits

Speech recognition uses OpenAI's [Whisper](https://github.com/openai/whisper) models (MIT) through
[sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx) (Apache-2.0), with
[Silero VAD](https://github.com/snakers4/silero-vad) (MIT) to find speech and
[OpenCC](https://github.com/BYVoid/OpenCC) (Apache-2.0) for Chinese script conversion.
