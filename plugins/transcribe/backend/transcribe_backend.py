"""Voice message transcription backend for Harmonic.

Local: Whisper on ONNX Runtime (sherpa-onnx, int8 on CPU), the same engine Harmonic uses on
every platform. Online, if the user chooses it: any OpenAI-compatible /audio/transcriptions
API, reached only through the host's network gate.
"""
import base64
import io
import json
import os
import threading
import time
import uuid

from harmonic_backend import Backend, HostError

app = Backend(max_workers=4)

HERE = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(HERE, "models.json"), encoding="utf-8") as f:
    CATALOG = json.load(f)

SAMPLE_RATE = 16000
# Whisper sees 30 s at a time. Longer audio is split, at pauses when VAD is on.
CHUNK_SECONDS = 28


def setting(key, default=None):
    return app.settings.get(key, default)


def decode_audio(audio: bytes):
    """Decode any container/codec Signal sends (AAC, Opus, MP3…) to 16 kHz mono float32."""
    import av
    import numpy as np

    resampler = av.AudioResampler(format="s16", layout="mono", rate=SAMPLE_RATE)
    chunks = []
    with av.open(io.BytesIO(audio)) as container:
        for frame in container.decode(audio=0):
            chunks.extend(f.to_ndarray() for f in resampler.resample(frame))
        chunks.extend(f.to_ndarray() for f in resampler.resample(None))
    if not chunks:
        return np.zeros(0, dtype=np.float32)
    return np.concatenate(chunks, axis=1).reshape(-1).astype(np.float32) / 32768.0


# ---- model files ----

_download_lock = threading.Lock()
SIZES = {"tiny": "105 MB", "base": "160 MB", "small": "375 MB", "distil-small.en": "300 MB", "medium": "945 MB", "turbo": "1 GB"}


def model_files(name, progress):
    """Paths to the model's files. The host downloads them once, from the sources declared in
    plugin.json, and refuses any file whose hash doesn't match models.json."""
    files = CATALOG["models"].get(name)
    if not files:
        raise ValueError(f"Unknown model {name!r}")
    with _download_lock:
        paths = {}
        for file, sha in files.items():
            dest = f"models/{name}/{file}"
            if not os.path.exists(os.path.join(app.data_dir, dest)):
                progress(f"Downloading the {name} model ({SIZES.get(name, 'once')})…")
            paths[file.split(name + "-", 1)[1]] = app.download(CATALOG["base_url"].format(name=name, file=file), sha, dest)
        if not os.path.exists(os.path.join(app.data_dir, "models", "silero_vad.onnx")):
            progress("Downloading the voice detector…")
        vad = app.download(CATALOG["vad"]["url"], CATALOG["vad"]["sha256"], "models/silero_vad.onnx")
    return paths, vad


# ---- recognition ----

class Local:
    """Whisper on ONNX Runtime, loaded on first use and unloaded when idle."""

    def __init__(self):
        self.recognizers = {}
        self.lock = threading.Lock()  # one transcription at a time; CPU-bound anyway
        self.last_used = 0.0
        threading.Thread(target=self._idle_reaper, daemon=True).start()

    def _recognizer(self, task, language, progress):
        import sherpa_onnx

        name = setting("model", "small")
        threads = int(setting("cpu_threads", 0) or 0) or max(1, min(8, (os.cpu_count() or 4) // 2))
        key = (name, threads, task, language)
        if key not in self.recognizers:
            files, vad = model_files(name, progress)
            progress(f"Loading {name} model…")
            t = time.time()
            self.recognizers = {k: v for k, v in self.recognizers.items() if k[0] == name and k[1] == threads}
            self.recognizers[key] = sherpa_onnx.OfflineRecognizer.from_whisper(
                encoder=files["encoder.int8.onnx"],
                decoder=files["decoder.int8.onnx"],
                tokens=files["tokens.txt"],
                language="" if language == "auto" else language,
                task=task,
                num_threads=threads,
            )
            self.vad_path = vad
            app.log("info", f"loaded {name} ({task}) in {time.time() - t:.1f}s")
        return self.recognizers[key]

    def _chunks(self, samples):
        """Pieces of at most CHUNK_SECONDS. With VAD on, silence is dropped and long audio is cut
        at pauses. Each piece is the original audio, pauses included: splicing speech together
        makes Whisper merge repeated phrases."""
        limit = CHUNK_SECONDS * SAMPLE_RATE
        if not setting("vad_filter", True):
            return [samples[i:i + limit] for i in range(0, max(len(samples), 1), limit)]
        import numpy as np
        import sherpa_onnx

        cfg = sherpa_onnx.VadModelConfig()
        cfg.silero_vad.model = self.vad_path
        cfg.silero_vad.min_silence_duration = 0.3
        cfg.silero_vad.max_speech_duration = CHUNK_SECONDS - 2
        cfg.sample_rate = SAMPLE_RATE
        vad = sherpa_onnx.VoiceActivityDetector(cfg, buffer_size_in_seconds=len(samples) // SAMPLE_RATE + 10)
        spans = []
        window = cfg.silero_vad.window_size
        padded = np.concatenate([samples, np.zeros(SAMPLE_RATE, dtype=np.float32)])
        for i in range(0, len(padded), window):
            vad.accept_waveform(padded[i:i + window])
            while not vad.empty():
                spans.append((vad.front.start, vad.front.start + len(vad.front.samples)))
                vad.pop()
        vad.flush()
        while not vad.empty():
            spans.append((vad.front.start, vad.front.start + len(vad.front.samples)))
            vad.pop()

        pad = SAMPLE_RATE // 4
        pieces = []
        for start, end in spans:
            start, end = max(0, start - pad), min(len(samples), end + pad)
            if pieces and end - pieces[-1][0] <= limit:
                pieces[-1][1] = end
            else:
                pieces.append([start, end])
        return [samples[s:e] for s, e in pieces]

    def _idle_reaper(self):
        while True:
            time.sleep(30)
            mins = setting("unload_after_minutes", 10)
            if mins and self.recognizers and time.time() - self.last_used > mins * 60:
                with self.lock:
                    if time.time() - self.last_used > mins * 60:
                        app.log("info", "unloading idle model")
                        self.recognizers = {}

    def transcribe(self, audio: bytes, progress, partial):
        with self.lock:
            task = "translate" if setting("translate") else "transcribe"
            language = setting("language", "auto")
            rec = self._recognizer(task, language, progress)
            progress("Transcribing…")
            samples = decode_audio(audio)
            parts, detected = [], None
            for chunk in self._chunks(samples):
                stream = rec.create_stream()
                stream.accept_waveform(SAMPLE_RATE, chunk)
                rec.decode_stream(stream)
                text = stream.result.text.strip()
                detected = detected or (getattr(stream.result, "lang", "") or "").strip("<|>") or None
                if text:
                    parts.append(text)
                    partial(" ".join(parts))
            self.last_used = time.time()
            text = " ".join(parts)
            if detected == "zh" and task == "transcribe" and text:
                text = to_chinese_script(text, setting("chinese_script", "simplified"))
            return {
                "text": text,
                "language": detected if language == "auto" else language,
                "duration": round(len(samples) / SAMPLE_RATE, 2),
                "model": setting("model", "small"),
                "task": task,
            }


_converters = {}


def to_chinese_script(text, script):
    """Whisper writes Chinese in whichever script it feels like; convert to the chosen one."""
    import opencc

    conv = "t2s" if script == "simplified" else "s2t"
    if conv not in _converters:
        _converters[conv] = opencc.OpenCC(conv)
    return _converters[conv].convert(text)


local = Local()

def multipart(fields: dict, file_name: str, file_bytes: bytes, content_type: str):
    boundary = uuid.uuid4().hex
    out = io.BytesIO()
    for k, v in fields.items():
        out.write(f'--{boundary}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode())
    out.write(
        f'--{boundary}\r\nContent-Disposition: form-data; name="file"; filename="{file_name}"\r\n'
        f"Content-Type: {content_type}\r\n\r\n".encode()
    )
    out.write(file_bytes)
    out.write(f"\r\n--{boundary}--\r\n".encode())
    return out.getvalue(), f"multipart/form-data; boundary={boundary}"


def transcribe_online(audio: bytes, content_type: str, progress):
    base = (setting("api_url") or "").rstrip("/")
    if not base:
        raise ValueError("Set the service address in Settings → Plugins first.")
    key = app.secret("api_key")
    task = "translate" if setting("translate") else "transcribe"
    fields = {"model": setting("api_model") or "whisper-1", "response_format": "verbose_json"}
    lang = setting("language", "auto")
    if lang != "auto" and task == "transcribe":
        fields["language"] = lang
    ext = {"audio/aac": "aac", "audio/mpeg": "mp3", "audio/ogg": "ogg", "audio/mp4": "m4a", "audio/wav": "wav"}
    body, ctype = multipart(fields, "voice." + ext.get(content_type, "aac"), audio, content_type)
    headers = {"Content-Type": ctype}
    if key:
        headers["Authorization"] = f"Bearer {key}"
    progress("Sending to online service…")
    path = "/audio/translations" if task == "translate" else "/audio/transcriptions"
    # The host refuses this unless the user has allowed this endpoint to reach this host.
    r = app.call(
        "net.request",
        {"endpoint": "transcription-api", "url": base + path, "method": "POST", "headers": headers,
         "body_b64": base64.b64encode(body).decode(), "timeout": 180},
        timeout=200,
    )
    text = base64.b64decode(r["body_b64"]).decode("utf-8", "replace")
    if r["status"] >= 400:
        try:
            msg = json.loads(text)["error"]["message"]
        except Exception:
            msg = text[:200]
        raise ValueError(f"The service said: {msg} ({r['status']})")
    data = json.loads(text)
    lang_name = data.get("language")
    return {
        "text": (data.get("text") or "").strip(),
        "language": LANG_CODES.get(lang_name, lang_name),
        "duration": data.get("duration"),
        "model": fields["model"],
        "task": task,
        "online": base.split("//", 1)[-1].split("/", 1)[0],
    }


# verbose_json reports languages by name ("english"); the UI wants codes.
LANG_CODES = {
    "english": "en", "spanish": "es", "french": "fr", "german": "de", "italian": "it", "portuguese": "pt",
    "dutch": "nl", "russian": "ru", "ukrainian": "uk", "polish": "pl", "turkish": "tr", "arabic": "ar",
    "hindi": "hi", "chinese": "zh", "japanese": "ja", "korean": "ko", "vietnamese": "vi",
}


def settings_fingerprint():
    """A cached transcript only counts if it came from the same settings."""
    if setting("provider") == "api":
        return {"provider": "api", "model": setting("api_model"), "task": "translate" if setting("translate") else "transcribe"}
    return {"provider": "local", "engine": "onnx", "model": setting("model", "small"), "task": "translate" if setting("translate") else "transcribe"}


@app.method("transcribe")
def transcribe(p):
    key = p.get("key") or ""
    fp = settings_fingerprint()
    if not p.get("force") and key and setting("cache_transcripts", True):
        hit = app.store_get("t:" + key)
        if hit and hit.get("fp") == fp:
            return {**hit["result"], "cached": True}

    progress = lambda s: app.emit("progress", {"key": key, "status": s})
    partial = lambda t: app.emit("progress", {"key": key, "partial": t})
    audio = base64.b64decode(p["audio_b64"])
    t = time.time()
    if fp["provider"] == "api":
        result = transcribe_online(audio, p.get("content_type") or "audio/aac", progress)
    else:
        result = local.transcribe(audio, progress, partial)
    result["elapsed"] = round(time.time() - t, 2)
    app.log("info", f"transcribed {result.get('duration')}s of audio in {result['elapsed']}s ({fp['provider']} {fp['model']})")
    if key and setting("cache_transcripts", True):
        app.store_set("t:" + key, {"fp": fp, "result": result})
    return result


@app.method("cached")
def cached(p):
    if not setting("cache_transcripts", True):
        return {}
    fp = settings_fingerprint()
    hits = {}
    for key in p.get("keys", []):
        hit = app.store_get("t:" + key)
        if hit and hit.get("fp") == fp:
            hits[key] = {**hit["result"], "cached": True}
    return hits


@app.method("clear_cache")
def clear_cache(_p):
    app.call("store.clear")
    return "Cleared"


@app.on_settings
def on_settings(s):
    if not s.get("cache_transcripts", True):
        # Turning remembering off also forgets what was remembered.
        try:
            app.call("store.clear")
        except HostError:
            pass


if __name__ == "__main__":
    app.run()
