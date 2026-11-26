"""A tiny backend the protocol tests (and the host's Rust tests) drive."""
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from harmonic_backend import Backend, HostError  # noqa: E402

app = Backend()


@app.method("echo")
def echo(params):
    app.emit("progress", {"pct": 50})
    print("stray print from handler")
    x = app.store_get("x")
    return {"echo": params, "x": x}


@app.method("boom")
def boom(params):
    raise ValueError("kaboom")


@app.method("settings")
def get_settings(params):
    return app.settings


@app.method("identity")
def identity(params):
    return {"plugin_id": app.plugin_id, "data_dir": app.data_dir}


@app.method("secret")
def get_secret(params):
    return app.secret("k")


@app.method("store_roundtrip")
def store_roundtrip(params):
    app.store_set("k", params["value"])
    return {"got": app.store_get("k"), "missing": app.store_get("nope", "fallback")}


@app.method("download")
def download(params):
    return app.download("https://models.example.com/a.onnx", "ab" * 32, "models/a.onnx")


@app.method("ask_host")
def ask_host(params):
    try:
        return {"ok": app.call(params["method"], params.get("params"), timeout=params.get("timeout", 5))}
    except HostError as e:
        return {"error": str(e)}


@app.method("sleep")
def sleep(params):
    time.sleep(params["seconds"])
    return params["seconds"]


@app.on_settings
def changed(settings):
    app.log("info", f"settings now {settings}")


@app.method("lazy_import")
def lazy_import(params):
    import ssl  # loads native libraries on first import
    return ssl is not None


app.run()
