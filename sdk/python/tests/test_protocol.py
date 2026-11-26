"""Protocol tests for harmonic_backend (SPEC.md §9).

Run with `python -m unittest discover -s sdk/python/tests`.
"""
import json
import os
import queue
import sys
import time
import unittest

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from harmonic_testing import BackendError, FakeHost  # noqa: E402

ECHO = os.path.join(os.path.dirname(os.path.abspath(__file__)), "echo_backend.py")


class ProtocolTest(unittest.TestCase):
    def setUp(self):
        self.host = FakeHost([sys.executable, ECHO])
        self.addCleanup(self.host.close)

    def test_initialize_sets_identity_and_settings(self):
        self.assertEqual(self.host.initialize({"a": 1}, plugin_id="echo-test", data_dir="C:/data"), {"ok": True})
        self.assertEqual(self.host.call("identity"), {"plugin_id": "echo-test", "data_dir": "C:/data"})
        self.assertEqual(self.host.call("settings"), {"a": 1})

    def test_settings_changed_updates_settings_and_fires_the_hook(self):
        self.host.initialize({"a": 1})
        self.host.notify("settings.changed", {"settings": {"a": 2}})
        self.assertEqual(self.host.call("settings"), {"a": 2})
        self.assertTrue(any("settings now {'a': 2}" in m for m in self.host.logs()), self.host.logs())

    def test_handlers_can_emit_events_and_call_the_host(self):
        self.host.initialize()
        self.host.store["x"] = "hello"
        rid = self.host.start_call("echo", {"n": 1})
        self.assertEqual(self.host.wait_for(rid), {"echo": {"n": 1}, "x": "hello"})
        self.assertEqual(self.host.events("progress"), [{"name": "progress", "data": {"pct": 50}}])
        request = next(m for m in self.host.messages if m.get("method") == "store.get")
        self.assertIsInstance(request["id"], str, "backend ids are strings, so they can't collide with the host's")
        event = next(i for i, m in enumerate(self.host.messages) if m.get("method") == "event")
        reply = next(i for i, m in enumerate(self.host.messages) if m.get("id") == rid and "method" not in m)
        self.assertLess(event, reply, "events arrive before the reply")

    def test_print_goes_to_stderr_not_the_protocol(self):
        self.host.initialize()
        self.host.call("echo")  # would fail to parse if the print reached stdout
        self.host.close()
        self.assertIn("stray print from handler", self.host.stderr())

    def test_unknown_methods_and_failing_handlers(self):
        self.host.initialize()
        with self.assertRaises(BackendError) as e:
            self.host.call("nope")
        self.assertEqual(e.exception.code, -32601)
        with self.assertRaises(BackendError) as e:
            self.host.call("boom")
        self.assertEqual((e.exception.code, str(e.exception)), (-32000, "kaboom"))
        self.assertEqual(self.host.call("settings"), {}, "still serving after errors")
        self.host.close()
        self.assertIn("ValueError: kaboom", self.host.stderr(), "tracebacks go to the plugin log")

    def test_host_errors_raise_host_error(self):
        self.host.initialize()
        self.assertEqual(self.host.call("ask_host", {"method": "shell.exec"}), {"error": "unknown host method 'shell.exec'"})

    def test_store_helpers(self):
        self.host.initialize()
        self.assertEqual(self.host.call("store_roundtrip", {"value": [1, "two"]}), {"got": [1, "two"], "missing": "fallback"})
        self.assertEqual(self.host.store, {"k": [1, "two"]})

    def test_secrets(self):
        self.host.initialize()
        self.host.secrets["k"] = "sk-123"
        self.assertEqual(self.host.call("secret"), "sk-123")

    def test_download_asks_the_host_and_returns_the_path(self):
        self.host.initialize()
        self.host.download = lambda p: f"/data/{p['dest']}"
        self.assertEqual(self.host.call("download"), "/data/models/a.onnx")
        self.assertEqual(self.host.requests[-1], ("files.download", {
            "url": "https://models.example.com/a.onnx", "sha256": "ab" * 32, "dest": "models/a.onnx"}))

    def test_calls_to_the_host_time_out(self):
        self.host.initialize()
        rid = self.host.start_call("ask_host", {"method": "store.get", "params": {"key": "k"}, "timeout": 0.3})
        request = self.host.recv()
        self.assertEqual(request["method"], "store.get")  # the test host never answers it
        reply = self.host.recv()
        self.assertEqual((reply["id"], reply["result"]), (rid, {"error": "store.get timed out after 0.3s"}))
        # A late answer to the abandoned request is ignored.
        self.host.send({"jsonrpc": "2.0", "id": request["id"], "result": "late"})
        self.assertEqual(self.host.call("settings"), {})

    def test_handlers_run_concurrently(self):
        self.host.initialize()
        t = time.time()
        a = self.host.start_call("sleep", {"seconds": 1.0})
        b = self.host.start_call("sleep", {"seconds": 1.0})
        self.assertEqual((self.host.wait_for(a), self.host.wait_for(b)), (1.0, 1.0))
        self.assertLess(time.time() - t, 1.8, "a slow call must not block the next (in sequence they'd take 2 s)")

    def test_survives_garbage_from_the_host(self):
        self.host.initialize()
        self.host.send_raw(b"this is not json\n")
        self.host.send_raw(b"[1, 2, 3]\n")
        self.host.send_raw(b"\n")
        self.host.send({"jsonrpc": "2.0", "id": "never-sent", "result": 1})  # reply to nothing
        self.host.notify("unknown.notification")
        self.assertEqual(self.host.call("settings"), {})
        self.host.close()
        self.assertIn("invalid JSON from host", self.host.stderr())

    def test_a_lazy_dll_import_does_not_hang(self):
        # Windows serializes calls on a synchronous pipe handle; see SPEC §9.
        self.host.initialize()
        self.assertTrue(self.host.call("lazy_import", timeout=30))

    def test_shutdown_exits_promptly_and_cleanly(self):
        self.host.initialize()
        t = time.time()
        self.assertEqual(self.host.close(), 0)
        self.assertLess(time.time() - t, 5)

    def test_the_host_going_away_fails_pending_calls_and_exits(self):
        self.host.initialize()
        self.host.start_call("ask_host", {"method": "store.get", "params": {"key": "k"}, "timeout": 30})
        self.assertEqual(self.host.recv()["method"], "store.get")
        self.host.proc.stdin.close()  # the host died
        reply = self.host.recv()
        self.assertEqual(reply["result"], {"error": "host disconnected"})
        self.assertEqual(self.host.proc.wait(5), 0)


class FakeHostTest(unittest.TestCase):
    def test_hangs_are_reported_not_waited_out(self):
        host = FakeHost([sys.executable, ECHO])
        self.addCleanup(host.close)
        host.initialize()
        host.start_call("sleep", {"seconds": 2})
        with self.assertRaises(queue.Empty):
            host.recv(timeout=0.2)

    def test_stdout_garbage_is_an_error(self):
        host = FakeHost([sys.executable, "-c", "print('not protocol')"])
        self.addCleanup(host.close)
        with self.assertRaises(json.JSONDecodeError):
            host.recv()


if __name__ == "__main__":
    unittest.main()
