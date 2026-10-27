"""Protocol tests for harmonic_backend: run with `python sdk/python/tests/test_protocol.py`."""
import json
import os
import queue
import subprocess
import sys
import threading
import time

ECHO = os.path.join(os.path.dirname(os.path.abspath(__file__)), "echo_backend.py")
failures = []


def check(cond, msg):
    print(("PASS " if cond else "FAIL ") + msg)
    if not cond:
        failures.append(msg)


def send(p, obj):
    p.stdin.write((json.dumps(obj) + "\n").encode("utf-8"))
    p.stdin.flush()


def recv(q, timeout=5):
    raw = q.get(timeout=timeout)  # raises queue.Empty on hang
    if raw is None:
        raise AssertionError("stdout closed")
    # json.loads fails if any stray print reached stdout.
    return json.loads(raw.decode("utf-8"))


def collect(q, done):
    msgs = []
    while True:
        m = recv(q)
        msgs.append(m)
        if done(m):
            return msgs


p = subprocess.Popen([sys.executable, ECHO], stdin=subprocess.PIPE,
                     stdout=subprocess.PIPE, stderr=subprocess.PIPE)
q = queue.Queue()
err_chunks = []


def read_out():
    for raw in p.stdout:
        q.put(raw)
    q.put(None)


threading.Thread(target=read_out, daemon=True).start()
threading.Thread(target=lambda: err_chunks.append(p.stderr.read()), daemon=True).start()

try:
    # 1. initialize
    send(p, {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "plugin_id": "echo-test", "harmonic_version": "0.1", "platform": "windows",
        "data_dir": "C:/data", "settings": {"a": 1}}})
    r = recv(q)
    check(r == {"jsonrpc": "2.0", "id": 1, "result": {"ok": True}}, f"initialize reply: {r}")

    # 2. settings.changed updates app.settings and fires on_settings (which logs)
    send(p, {"jsonrpc": "2.0", "method": "settings.changed", "params": {"settings": {"a": 2}}})
    send(p, {"jsonrpc": "2.0", "id": 2, "method": "settings", "params": {}})
    msgs = collect(q, lambda m: m.get("id") == 2)
    check(msgs[-1]["result"] == {"a": 2}, f"settings reflects settings.changed: {msgs[-1]}")
    check(any(m.get("method") == "log" and "settings now" in m["params"]["message"] for m in msgs),
          "on_settings fired and sent a log notification")

    # 3. handler emits, then calls host store.get, which the test answers
    send(p, {"jsonrpc": "2.0", "id": 3, "method": "echo", "params": {"n": 1}})
    before = collect(q, lambda m: m.get("method") == "secrets.get" or m.get("method") == "store.get")
    req = before[-1]
    check(req.get("method") == "store.get" and req["params"] == {"key": "x"} and isinstance(req["id"], str),
          f"host request store.get with string id: {req}")
    check(any(m.get("method") == "event" and m["params"] == {"name": "progress", "data": {"pct": 50}}
              for m in before), "progress event arrived before store.get")
    send(p, {"jsonrpc": "2.0", "id": req["id"], "result": "hello"})
    after = collect(q, lambda m: m.get("id") == 3)
    final = after[-1]
    check(final["result"] == {"echo": {"n": 1}, "x": "hello"}, f"echo result: {final}")
    all_msgs = before + after
    ev_idx = next(i for i, m in enumerate(all_msgs) if m.get("method") == "event")
    resp_idx = next(i for i, m in enumerate(all_msgs) if m.get("id") == 3)
    check(ev_idx < resp_idx, f"event (index {ev_idx}) arrived before final response (index {resp_idx})")

    # 4. unknown method -> -32601
    send(p, {"jsonrpc": "2.0", "id": 4, "method": "nope", "params": {}})
    r = recv(q)
    check(r["id"] == 4 and r["error"]["code"] == -32601, f"unknown method error: {r}")

    # 5. handler raises -> -32000 with str(e)
    send(p, {"jsonrpc": "2.0", "id": 5, "method": "boom", "params": {}})
    r = recv(q)
    check(r["id"] == 5 and r["error"]["code"] == -32000 and r["error"]["message"] == "kaboom",
          f"raising handler error: {r}")

    # 6. host error response -> HostError inside handler -> -32000 with host's message
    send(p, {"jsonrpc": "2.0", "id": 6, "method": "secret", "params": {}})
    req = recv(q)
    check(req.get("method") == "secrets.get" and req["params"] == {"key": "k"}, f"secrets.get request: {req}")
    send(p, {"jsonrpc": "2.0", "id": req["id"], "error": {"code": -1, "message": "no consent"}})
    r = recv(q)
    check(r["id"] == 6 and r["error"]["code"] == -32000 and r["error"]["message"] == "no consent",
          f"host error propagated as HostError: {r}")

    # 6b. a handler that loads a DLL lazily must not hang while the reader waits on stdin
    #     (Windows serializes calls on a synchronous pipe handle; see SPEC §9)
    send(p, {"jsonrpc": "2.0", "id": 7, "method": "lazy_import", "params": {}})
    r = recv(q, timeout=20)
    check(r["id"] == 7 and r.get("result") is True, f"lazy DLL import finished: {r}")

    # 7. shutdown notification -> process exits within 5 s
    t0 = time.time()
    send(p, {"jsonrpc": "2.0", "method": "shutdown", "params": {}})
    try:
        rc = p.wait(timeout=5)
        check(rc == 0, f"process exited with code {rc} after {time.time() - t0:.2f}s")
    except subprocess.TimeoutExpired:
        check(False, "process did not exit within 5 s of shutdown")
finally:
    if p.poll() is None:
        p.kill()
        p.wait()

time.sleep(0.2)
stderr = b"".join(err_chunks).decode("utf-8", "replace")
check("stray print from handler" in stderr, "print() inside handler went to stderr")
check("ValueError: kaboom" in stderr, "handler exception traceback written to stderr")

print()
print("FAILURES: %d" % len(failures))
sys.exit(1 if failures else 0)
