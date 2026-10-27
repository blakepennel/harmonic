"""A tiny backend the protocol tests drive."""
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
from harmonic_backend import Backend  # noqa: E402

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


@app.method("secret")
def get_secret(params):
    return app.secret("k")


@app.on_settings
def changed(settings):
    app.log("info", f"settings now {settings}")



@app.method("lazy_import")
def lazy_import(params):
    import ssl  # loads native libraries on first import
    return ssl is not None


app.run()
