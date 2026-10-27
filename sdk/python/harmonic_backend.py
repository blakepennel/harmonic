"""Stdlib-only helper for Harmonic plugin backends (SPEC.md §9).

JSON-RPC 2.0 over stdin/stdout, one object per line, UTF-8.
"""

import atexit
import json
import os
import sys
import threading
import traceback
from concurrent.futures import ThreadPoolExecutor

# Protocol writes go to the real stdout. Anything a plugin prints goes to stderr
# (the plugin log), so a stray print can never corrupt a protocol line.
_stdout = sys.stdout.buffer
sys.stdout = sys.stderr


def _private_stdin():
    """The protocol input, kept away from the process's standard input handle.

    On Windows, while the reader thread is blocked reading a synchronous pipe, every other
    call on that handle waits too. Each DLL loaded later (numpy, onnxruntime…) has its C
    runtime query the standard handles, so a lazy import would hang until the host's next
    message. Reading from a duplicate and pointing standard input at NUL avoids that.
    """
    if sys.platform != "win32":
        return sys.stdin.buffer
    import ctypes
    import msvcrt

    private = os.dup(0)
    os.close(0)
    nul = os.open(os.devnull, os.O_RDONLY)  # takes fd 0
    ctypes.windll.kernel32.SetStdHandle(-10, msvcrt.get_osfhandle(nul))  # STD_INPUT_HANDLE
    sys.stdin = open(nul, closefd=False)
    return os.fdopen(private, "rb")


_stdin = _private_stdin()


def _exit_zero():
    sys.stderr.flush()
    os._exit(0)


class HostError(Exception):
    """The host answered a call() with an error, or disconnected before answering."""


class Backend:
    def __init__(self, max_workers=4):
        self.settings = {}
        self.plugin_id = None
        self.data_dir = None
        self._methods = {}
        self._on_settings = None
        self._pool = ThreadPoolExecutor(max_workers=max_workers)
        self._write_lock = threading.Lock()
        self._pending_lock = threading.Lock()
        self._pending = {}  # request id -> [Event, response]
        self._next_id = 0
        self._closed = False
        self._stop = threading.Event()

    # Registration

    def method(self, name):
        def register(fn):
            self._methods[name] = fn
            return fn
        return register

    def on_settings(self, fn):
        self._on_settings = fn
        return fn

    # Outgoing

    def _write(self, text):
        with self._write_lock:
            _stdout.write((text + "\n").encode("utf-8"))
            _stdout.flush()

    def _send(self, obj):
        self._write(json.dumps(obj))

    def _error(self, rid, code, message):
        self._send({"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}})

    def emit(self, name, data=None):
        self._send({"jsonrpc": "2.0", "method": "event", "params": {"name": name, "data": data}})

    def log(self, level, message):
        self._send({"jsonrpc": "2.0", "method": "log", "params": {"level": level, "message": message}})

    def call(self, method, params=None, timeout=60):
        with self._pending_lock:
            if self._closed:
                raise HostError("host disconnected")
            self._next_id += 1
            rid = f"b{self._next_id}"  # strings, so they never collide with host ids
            slot = [threading.Event(), None]
            self._pending[rid] = slot
        self._send({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}})
        if not slot[0].wait(timeout):
            with self._pending_lock:
                self._pending.pop(rid, None)
            raise HostError(f"{method} timed out after {timeout}s")
        response = slot[1]
        if "error" in response:
            raise HostError(response["error"].get("message", "host error"))
        return response.get("result")

    def store_get(self, key, default=None):
        value = self.call("store.get", {"key": key})
        return default if value is None else value

    def store_set(self, key, value):
        self.call("store.set", {"key": key, "value": value})

    def secret(self, key):
        return self.call("secrets.get", {"key": key})

    def download(self, url, sha256, dest, timeout=3600):
        """Fetch a pinned file into the plugin's data folder; returns its path.

        The host checks `url` against the manifest's `downloads` sources and the file against
        `sha256`, and skips the download if `dest` already exists.
        """
        return self.call("files.download", {"url": url, "sha256": sha256, "dest": dest}, timeout=timeout)["path"]

    # Incoming

    def run(self):
        threading.Thread(target=self._read_loop, daemon=True).start()
        self._stop.wait()
        self._pool.shutdown(wait=False)
        if not self._closed:
            # Shutdown arrived with stdin still open, so the reader is blocked in
            # read(). Windows crashes (access violation) when teardown finds a daemon
            # thread in that state, so end the process before teardown runs.
            atexit.register(_exit_zero)

    def _read_loop(self):
        try:
            for raw in _stdin:
                line = raw.decode("utf-8").strip()
                if not line:
                    continue
                try:
                    self._dispatch(line)
                except Exception:
                    # A bad message must not kill the reader, or every later call hangs.
                    traceback.print_exc()
        finally:
            self._fail_pending()
            self._stop.set()

    def _dispatch(self, line):
        try:
            msg = json.loads(line)
        except ValueError:
            print(f"harmonic: invalid JSON from host: {line[:200]}", file=sys.stderr)
            return
        if not isinstance(msg, dict):
            return
        if "method" not in msg:
            self._resolve(msg)
        elif "id" in msg:
            self._handle_request(msg)
        else:
            self._handle_notification(msg)

    def _resolve(self, msg):
        with self._pending_lock:
            slot = self._pending.pop(msg.get("id"), None)
        if slot is not None:
            slot[1] = msg
            slot[0].set()

    def _fail_pending(self):
        with self._pending_lock:
            self._closed = True
            pending, self._pending = self._pending, {}
        for slot in pending.values():
            slot[1] = {"error": {"message": "host disconnected"}}
            slot[0].set()

    def _handle_request(self, msg):
        rid, method = msg["id"], msg["method"]
        params = msg.get("params") or {}
        if method == "initialize":
            # Handled on the reader thread so later requests see the settings.
            self.plugin_id = params.get("plugin_id")
            self.data_dir = params.get("data_dir")
            self.settings = params.get("settings") or {}
            self._send({"jsonrpc": "2.0", "id": rid, "result": {"ok": True}})
            return
        handler = self._methods.get(method)
        if handler is None:
            self._error(rid, -32601, f"method not found: {method}")
            return
        # Run off the reader thread so a handler can call() without deadlocking it.
        self._pool.submit(self._run_handler, rid, handler, params)

    def _run_handler(self, rid, handler, params):
        try:
            payload = json.dumps({"jsonrpc": "2.0", "id": rid, "result": handler(params)})
        except Exception as e:
            traceback.print_exc()
            self._error(rid, -32000, str(e))
            return
        self._write(payload)

    def _handle_notification(self, msg):
        method, params = msg["method"], msg.get("params") or {}
        if method == "settings.changed":
            self.settings = params.get("settings") or {}
            if self._on_settings is not None:
                self._pool.submit(self._run_settings, self.settings)
        elif method == "shutdown":
            self._stop.set()

    def _run_settings(self, settings):
        try:
            self._on_settings(settings)
        except Exception:
            traceback.print_exc()
