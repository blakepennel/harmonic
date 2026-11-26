"""A stand-in Harmonic host for testing plugin backends.

Runs a backend as a real child process and speaks the protocol to it (SPEC.md §9), answering its
requests from in-memory fakes:

    host = FakeHost([sys.executable, "-m", "my_backend"], cwd="backend")
    host.initialize(settings={"model": "small"})
    result = host.call("transcribe", {"key": "k"})
    host.close()

`store`, `secrets`, and the `net` / `download` handlers are plain attributes, so tests can
inspect and change them. Everything the backend sends is recorded in `messages`.
"""
import json
import os
import queue
import subprocess
import sys
import threading

SDK_DIR = os.path.dirname(os.path.abspath(__file__))


class BackendError(Exception):
    """The backend answered a call with a JSON-RPC error."""

    def __init__(self, error):
        super().__init__(error.get("message"))
        self.code = error.get("code")


class FakeHost:
    def __init__(self, argv, cwd=None, env=None):
        env = {**os.environ, **(env or {}), "PYTHONIOENCODING": "utf-8", "PYTHONUNBUFFERED": "1"}
        env["PYTHONPATH"] = os.pathsep.join(p for p in [SDK_DIR, env.get("PYTHONPATH")] if p)
        self.proc = subprocess.Popen(argv, cwd=cwd, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        self.store = {}
        self.secrets = {}
        self.messages = []  # everything the backend sent, in order
        self.requests = []  # host requests the backend made: (method, params)
        # net.request handler: params -> {"status", "headers", "body_b64"}; raise to refuse.
        self.net = lambda params: (_ for _ in ()).throw(RuntimeError("consent_required: no network in tests"))
        # files.download handler: params -> path
        self.download = lambda params: os.path.join("downloads", params["dest"])
        self._next_id = 0
        self._replies = {}  # replies that arrived while waiting for another call
        self._lines = queue.Queue()
        self._stderr = []
        threading.Thread(target=self._pump, daemon=True).start()
        threading.Thread(target=lambda: self._stderr.append(self.proc.stderr.read()), daemon=True).start()

    # ---- protocol ----

    def _pump(self):
        for raw in self.proc.stdout:
            self._lines.put(raw)
        self._lines.put(None)

    def send(self, obj):
        self.proc.stdin.write((json.dumps(obj) + "\n").encode("utf-8"))
        self.proc.stdin.flush()

    def send_raw(self, line: bytes):
        self.proc.stdin.write(line)
        self.proc.stdin.flush()

    def notify(self, method, params=None):
        self.send({"jsonrpc": "2.0", "method": method, "params": params or {}})

    def recv(self, timeout=10):
        raw = self._lines.get(timeout=timeout)  # raises queue.Empty if the backend hangs
        if raw is None:
            raise EOFError("backend closed stdout")
        msg = json.loads(raw.decode("utf-8"))  # fails if anything but protocol reached stdout
        self.messages.append(msg)
        return msg

    def start_call(self, method, params=None):
        self._next_id += 1
        self.send({"jsonrpc": "2.0", "id": self._next_id, "method": method, "params": params or {}})
        return self._next_id

    def wait_for(self, rid, timeout=10):
        """Serves the backend's requests until the reply to `rid` arrives, and returns it.
        Replies to other calls that arrive first are kept for their own wait_for."""
        msg = self._replies.pop(rid, None)
        while msg is None:
            m = self.recv(timeout)
            if "method" in m and "id" in m:
                self._answer(m)
            elif "method" not in m and "id" in m:
                if m["id"] == rid:
                    msg = m
                else:
                    self._replies[m["id"]] = m
        if "error" in msg:
            raise BackendError(msg["error"])
        return msg.get("result")

    def call(self, method, params=None, timeout=10):
        return self.wait_for(self.start_call(method, params), timeout)

    def initialize(self, settings=None, plugin_id="test-plugin", data_dir="data"):
        return self.call("initialize", {"plugin_id": plugin_id, "harmonic_version": "0.1.0", "platform": sys.platform,
                                        "data_dir": data_dir, "settings": settings or {}})

    def _answer(self, msg):
        method, params = msg["method"], msg.get("params") or {}
        self.requests.append((method, params))
        try:
            if method == "store.get":
                result = self.store.get(params["key"])
            elif method == "store.set":
                if params.get("value") is None:
                    self.store.pop(params["key"], None)
                else:
                    self.store[params["key"]] = params["value"]
                result = None
            elif method == "store.clear":
                self.store.clear()
                result = None
            elif method == "secrets.get":
                result = self.secrets.get(params["key"])
            elif method == "net.request":
                result = self.net(params)
            elif method == "files.download":
                result = {"path": self.download(params)}
            else:
                raise RuntimeError(f"unknown host method {method!r}")
        except Exception as e:  # noqa: BLE001 — every failure goes back to the backend as an error
            self.send({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32000, "message": str(e)}})
        else:
            self.send({"jsonrpc": "2.0", "id": msg["id"], "result": result})

    # ---- inspection ----

    def events(self, name=None):
        return [m["params"] for m in self.messages if m.get("method") == "event" and (name is None or m["params"]["name"] == name)]

    def logs(self):
        return [m["params"]["message"] for m in self.messages if m.get("method") == "log"]

    def stderr(self):
        return b"".join(self._stderr).decode("utf-8", "replace")

    def close(self, timeout=5):
        """Sends shutdown and returns the exit code."""
        if self.proc.poll() is None:
            try:
                self.notify("shutdown")
            except OSError:
                pass
        try:
            return self.proc.wait(timeout)
        finally:
            if self.proc.poll() is None:
                self.proc.kill()
                self.proc.wait()
            for stream in (self.proc.stdin, self.proc.stdout, self.proc.stderr):
                try:
                    stream.close()
                except OSError:
                    pass
