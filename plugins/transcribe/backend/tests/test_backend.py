"""Tests for the transcription backend, run as a real process against a fake host.

Run with `python -m unittest discover -s plugins/transcribe/backend/tests`.

On-device recognition needs sherpa-onnx and a downloaded model, so it isn't covered here; the
online path, caching, settings handling, and the model catalog are.
"""
import base64
import email.parser
import email.policy
import json
import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
BACKEND = os.path.dirname(HERE)
PLUGIN = os.path.dirname(BACKEND)
ROOT = os.path.dirname(os.path.dirname(PLUGIN))
sys.path.insert(0, os.path.join(ROOT, "sdk", "python"))
from harmonic_testing import BackendError, FakeHost  # noqa: E402

AUDIO = b"\x00\x01fake-aac-bytes\xff"
ONLINE = {"provider": "api", "api_url": "https://api.example.com/v1/", "api_model": "whisper-1", "language": "auto",
          "translate": False, "cache_transcripts": True}


def multipart_fields(params):
    """The form fields and file a net.request body carries."""
    body = base64.b64decode(params["body_b64"])
    raw = b"Content-Type: " + params["headers"]["Content-Type"].encode() + b"\r\n\r\n" + body
    msg = email.parser.BytesParser(policy=email.policy.HTTP).parsebytes(raw)
    fields, files = {}, {}
    for part in msg.iter_parts():
        name = part.get_param("name", header="content-disposition")
        if part.get_filename():
            files[name] = (part.get_filename(), part.get_content_type(), part.get_payload(decode=True))
        else:
            fields[name] = part.get_content().strip()
    return fields, files


def reply(status, body):
    data = body if isinstance(body, bytes) else json.dumps(body).encode()
    return {"status": status, "headers": {"content-type": "application/json"}, "body_b64": base64.b64encode(data).decode()}


class BackendTest(unittest.TestCase):
    def start(self, settings):
        self.host = FakeHost([sys.executable, "-m", "transcribe_backend"], cwd=BACKEND)
        self.addCleanup(self.host.close)
        self.host.initialize(settings, plugin_id="transcribe", data_dir=os.path.join(HERE, "no-data"))
        self.sent = []

        def net(params):
            self.sent.append(params)
            return self.response

        self.host.net = net
        self.response = reply(200, {"text": "  Hola, ¿cómo estás?  ", "language": "spanish", "duration": 3.2})
        return self.host

    def transcribe(self, key="k1", **extra):
        return self.host.call("transcribe", {"key": key, "audio_b64": base64.b64encode(AUDIO).decode(), **extra})


class OnlineTest(BackendTest):
    def test_sends_the_audio_to_the_configured_service(self):
        self.start(ONLINE)
        self.host.secrets["api_key"] = "sk-test"
        result = self.transcribe(content_type="audio/aac")
        self.assertEqual(result["text"], "Hola, ¿cómo estás?")
        self.assertEqual(result["language"], "es", "verbose_json names languages; the UI wants codes")
        self.assertEqual(result["online"], "api.example.com")
        self.assertEqual((result["model"], result["task"], result["duration"]), ("whisper-1", "transcribe", 3.2))
        self.assertIn("elapsed", result)

        (p,) = self.sent
        self.assertEqual(p["endpoint"], "transcription-api")
        self.assertEqual(p["url"], "https://api.example.com/v1/audio/transcriptions", "no doubled slash")
        self.assertEqual(p["method"], "POST")
        self.assertEqual(p["headers"]["Authorization"], "Bearer sk-test")
        fields, files = multipart_fields(p)
        self.assertEqual(fields, {"model": "whisper-1", "response_format": "verbose_json"})
        self.assertEqual(files["file"], ("voice.aac", "audio/aac", AUDIO))

    def test_a_chosen_language_is_sent_when_transcribing(self):
        self.start({**ONLINE, "language": "es", "api_model": ""})
        self.transcribe()
        fields, _ = multipart_fields(self.sent[0])
        self.assertEqual(fields, {"model": "whisper-1", "response_format": "verbose_json", "language": "es"})

    def test_translation_uses_the_translations_endpoint_without_a_language(self):
        self.start({**ONLINE, "language": "es", "translate": True})
        result = self.transcribe()
        self.assertTrue(self.sent[0]["url"].endswith("/audio/translations"))
        self.assertNotIn("language", multipart_fields(self.sent[0])[0])
        self.assertEqual(result["task"], "translate")

    def test_no_key_means_no_authorization_header(self):
        self.start(ONLINE)
        self.transcribe()
        self.assertNotIn("Authorization", self.sent[0]["headers"])

    def test_file_names_follow_the_audio_type(self):
        self.start(ONLINE)
        for ctype, name in [("audio/ogg", "voice.ogg"), ("audio/mpeg", "voice.mp3"), ("audio/mp4", "voice.m4a"),
                            ("audio/x-unknown", "voice.aac")]:
            self.transcribe(key=ctype, content_type=ctype)
            self.assertEqual(multipart_fields(self.sent[-1])[1]["file"][:2], (name, ctype))

    def test_unknown_language_names_pass_through(self):
        self.start(ONLINE)
        self.response = reply(200, {"text": "x", "language": "klingon"})
        self.assertEqual(self.transcribe()["language"], "klingon")

    def test_service_errors_are_explained(self):
        self.start(ONLINE)
        self.response = reply(401, {"error": {"message": "Invalid API key"}})
        with self.assertRaises(BackendError) as e:
            self.transcribe()
        self.assertEqual(str(e.exception), "The service said: Invalid API key (401)")

        self.response = reply(502, b"<html>Bad gateway</html>")
        with self.assertRaises(BackendError) as e:
            self.transcribe()
        self.assertEqual(str(e.exception), "The service said: <html>Bad gateway</html> (502)")

    def test_refused_consent_reaches_the_runtime_intact(self):
        # The runtime looks for "consent_required: <plugin>/<endpoint>" to show the dialog.
        self.start(ONLINE)

        def refuse(params):
            raise RuntimeError("consent_required: transcribe/transcription-api has no permission to contact api.example.com")

        self.host.net = refuse
        with self.assertRaises(BackendError) as e:
            self.transcribe()
        self.assertRegex(str(e.exception), r"^consent_required: transcribe/transcription-api ")
        self.assertNotIn("t:k1", self.host.store, "nothing is cached from a failed request")

    def test_requires_a_service_address(self):
        self.start({**ONLINE, "api_url": ""})
        with self.assertRaises(BackendError) as e:
            self.transcribe()
        self.assertIn("Set the service address", str(e.exception))
        self.assertEqual(self.sent, [])


class CacheTest(BackendTest):
    def test_results_are_saved_and_reused(self):
        self.start(ONLINE)
        first = self.transcribe()
        self.assertEqual(self.host.store["t:k1"]["result"]["text"], "Hola, ¿cómo estás?")
        again = self.transcribe()
        self.assertTrue(again["cached"])
        self.assertEqual(again["text"], first["text"])
        self.assertEqual(len(self.sent), 1, "the saved transcript was used, not the service")

    def test_force_transcribes_again(self):
        self.start(ONLINE)
        self.transcribe()
        self.assertNotIn("cached", self.transcribe(force=True))
        self.assertEqual(len(self.sent), 2)

    def test_a_result_only_counts_for_the_settings_that_made_it(self):
        self.start(ONLINE)
        self.transcribe()
        self.host.notify("settings.changed", {"settings": {**ONLINE, "translate": True}})
        self.assertNotIn("cached", self.transcribe())
        self.assertEqual(len(self.sent), 2)

    def test_cached_lookup_returns_only_matching_hits(self):
        self.start(ONLINE)
        self.transcribe(key="a")
        self.host.store["t:stale"] = {"fp": {"provider": "local", "engine": "onnx", "model": "tiny", "task": "transcribe"},
                                      "result": {"text": "old"}}
        hits = self.host.call("cached", {"keys": ["a", "stale", "missing"]})
        self.assertEqual(list(hits), ["a"])
        self.assertTrue(hits["a"]["cached"])

    def test_nothing_is_saved_or_read_when_remembering_is_off(self):
        self.start({**ONLINE, "cache_transcripts": False})
        self.host.store["t:k1"] = {"fp": {}, "result": {"text": "should not be read"}}
        self.transcribe()
        self.assertEqual(self.host.call("cached", {"keys": ["k1"]}), {})
        self.assertNotIn(("store.get", {"key": "t:k1"}), self.host.requests)
        self.assertEqual(self.host.store["t:k1"]["result"]["text"], "should not be read", "not overwritten either")

    def test_turning_remembering_off_forgets_everything(self):
        self.start(ONLINE)
        self.transcribe()
        self.host.notify("settings.changed", {"settings": {**ONLINE, "cache_transcripts": False}})
        # The hook runs on a worker thread; keep the conversation going until its request lands.
        for _ in range(100):
            self.host.call("cached", {"keys": []})
            if ("store.clear", {}) in self.host.requests:
                break
        self.assertEqual(self.host.store, {})

    def test_clear_cache(self):
        self.start(ONLINE)
        self.transcribe()
        self.assertEqual(self.host.call("clear_cache"), "Cleared")
        self.assertEqual(self.host.store, {})

    def test_progress_events_carry_the_message_key(self):
        self.start(ONLINE)
        self.transcribe(key="msg-7")
        self.assertIn({"name": "progress", "data": {"key": "msg-7", "status": "Sending to online service…"}}, self.host.events())


class CatalogTest(unittest.TestCase):
    """models.json must agree with plugin.json and the backend, or a model can't be downloaded."""

    @classmethod
    def setUpClass(cls):
        with open(os.path.join(BACKEND, "models.json"), encoding="utf-8") as f:
            cls.catalog = json.load(f)
        with open(os.path.join(PLUGIN, "plugin.json"), encoding="utf-8") as f:
            cls.manifest = json.load(f)
        with open(os.path.join(BACKEND, "transcribe_backend.py"), encoding="utf-8") as f:
            cls.source = f.read()

    def allowed(self, url):
        return url.startswith("https://") and any(url.startswith(s) for s in self.manifest["permissions"]["downloads"])

    def test_every_model_has_pinned_encoder_decoder_and_tokens(self):
        sha = re.compile(r"^[0-9a-f]{64}$")
        for name, files in self.catalog["models"].items():
            self.assertEqual(sorted(f.split(name + "-", 1)[1] for f in files), ["decoder.int8.onnx", "encoder.int8.onnx", "tokens.txt"], name)
            for file, digest in files.items():
                self.assertRegex(digest, sha, f"{name}/{file}")
                self.assertTrue(file.startswith(name + "-"), file)
        self.assertRegex(self.catalog["vad"]["sha256"], sha)

    def test_downloads_come_only_from_declared_sources(self):
        for name, files in self.catalog["models"].items():
            for file in files:
                self.assertTrue(self.allowed(self.catalog["base_url"].format(name=name, file=file)), f"{name}/{file}")
        self.assertTrue(self.allowed(self.catalog["vad"]["url"]))

    def test_settings_offer_exactly_the_catalog_models(self):
        model = next(s for s in self.manifest["settings"] if s["key"] == "model")
        offered = [o[0] for o in model["options"]]
        self.assertEqual(sorted(offered), sorted(self.catalog["models"]))
        self.assertIn(model["default"], offered)

    def test_every_model_has_a_download_size_for_the_progress_message(self):
        sizes = set(re.findall(r'"([\w.-]+)": "[\d.]+ [MG]B"', self.source))
        self.assertEqual(sizes, set(self.catalog["models"]))


if __name__ == "__main__":
    unittest.main()
