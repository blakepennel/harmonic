//! Plugin backends: one process per plugin, JSON-RPC 2.0 over stdio (SPEC §9).

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;

use crate::state::App;

type Reply = std::result::Result<Value, String>;

pub struct Backend {
    stdin: tokio::sync::Mutex<ChildStdin>,
    pending: Mutex<HashMap<u64, oneshot::Sender<Reply>>>,
    next_id: AtomicU64,
    child: tokio::sync::Mutex<Child>,
}

impl Backend {
    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).await?;
        rx.await.map_err(|_| anyhow!("plugin backend exited"))?.map_err(|e| anyhow!(e))
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send(json!({ "jsonrpc": "2.0", "method": method, "params": params })).await
    }

    async fn send(&self, msg: Value) -> Result<()> {
        let mut line = msg.to_string();
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        stdin.write_all(line.as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }

    pub async fn shutdown(&self) {
        let _ = self.notify("shutdown", json!({})).await;
        let mut child = self.child.lock().await;
        if tokio::time::timeout(std::time::Duration::from_secs(3), child.wait()).await.is_err() {
            let _ = child.kill().await;
        }
    }
}

/// `{python}` in a manifest command: the plugin's own venv if it has one, else python on PATH.
fn resolve_program(arg: &str, plugin_dir: &std::path::Path) -> String {
    if arg != "{python}" {
        return arg.to_string();
    }
    #[cfg(windows)]
    let venv = plugin_dir.join(".venv/Scripts/python.exe");
    #[cfg(not(windows))]
    let venv = plugin_dir.join(".venv/bin/python");
    if venv.exists() {
        venv.to_string_lossy().into_owned()
    } else if cfg!(windows) {
        "python".into()
    } else {
        "python3".into()
    }
}

/// The plugin's running backend, starting it on first use.
pub async fn get(app: &Arc<App>, plugin_id: &str) -> Result<Arc<Backend>> {
    let mut backends = app.backends.lock().await;
    if let Some(b) = backends.get(plugin_id) {
        return Ok(b.clone());
    }
    let plugin = app.plugin(plugin_id)?;
    let spec = plugin.manifest.backend.as_ref().ok_or_else(|| anyhow!("{plugin_id} has no backend"))?;
    let program = resolve_program(&spec.command[0], &plugin.dir);
    let args: Vec<String> = spec.command[1..].iter().map(|a| resolve_program(a, &plugin.dir)).collect();
    let cwd = spec.cwd.as_ref().map(|c| plugin.dir.join(c)).unwrap_or_else(|| plugin.dir.clone());
    let data_dir = app.plugin_dir(plugin_id);
    std::fs::create_dir_all(&data_dir)?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(data_dir.join("backend.log"))?;

    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(log))
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .kill_on_drop(true);
    if let Some(sdk) = &app.sdk_dir {
        cmd.env("PYTHONPATH", sdk);
    }
    crate::platform::hide_console(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| anyhow!("couldn't start {plugin_id} backend ({program}): {e}"))?;
    log::info!("started {plugin_id} backend: {program} {}", args.join(" "));

    let stdout = child.stdout.take().unwrap();
    let backend = Arc::new(Backend {
        stdin: tokio::sync::Mutex::new(child.stdin.take().unwrap()),
        pending: Mutex::new(HashMap::new()),
        next_id: AtomicU64::new(1),
        child: tokio::sync::Mutex::new(child),
    });
    backends.insert(plugin_id.to_string(), backend.clone());
    drop(backends);

    tokio::spawn(read_loop(app.clone(), plugin_id.to_string(), backend.clone(), stdout));

    let init = json!({
        "plugin_id": plugin_id,
        "harmonic_version": env!("CARGO_PKG_VERSION"),
        "platform": crate::PLATFORM,
        "data_dir": data_dir,
        "settings": app.settings(plugin_id)?,
    });
    if let Err(e) = backend.call("initialize", init).await {
        app.backends.lock().await.remove(plugin_id);
        return Err(anyhow!("{plugin_id} backend failed to initialize: {e}"));
    }
    Ok(backend)
}

async fn read_loop(app: Arc<App>, plugin_id: String, backend: Arc<Backend>, stdout: tokio::process::ChildStdout) {
    let mut lines = BufReader::new(stdout).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            log::warn!("{plugin_id} backend wrote non-JSON to stdout");
            continue;
        };
        match (msg.get("method").and_then(Value::as_str), msg.get("id")) {
            // A response to one of our calls.
            (None, Some(id)) => {
                let Some(tx) = id.as_u64().and_then(|id| backend.pending.lock().unwrap().remove(&id)) else { continue };
                let reply = match msg.get("error") {
                    Some(e) => Err(e["message"].as_str().unwrap_or("backend error").to_string()),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.send(reply);
            }
            // A request from the backend to the host.
            (Some(method), Some(id)) => {
                let (app, plugin_id, backend) = (app.clone(), plugin_id.clone(), backend.clone());
                let (method, id, params) = (method.to_string(), id.clone(), msg["params"].clone());
                tokio::spawn(async move {
                    let reply = match handle_host_request(&app, &plugin_id, &method, params).await {
                        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                        Err(e) => {
                            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": format!("{e:#}") } })
                        }
                    };
                    let _ = backend.send(reply).await;
                });
            }
            // A notification.
            (Some("event"), None) => {
                let p = &msg["params"];
                crate::bridge::emit(&app, &plugin_id, p["name"].as_str().unwrap_or(""), p["data"].clone()).await;
            }
            (Some("log"), None) => log::info!("[{plugin_id}] {}", msg["params"]["message"].as_str().unwrap_or("")),
            _ => {}
        }
    }
    log::info!("{plugin_id} backend exited");
    backend.pending.lock().unwrap().clear();
    let mut backends = app.backends.lock().await;
    if backends.get(&plugin_id).is_some_and(|b| Arc::ptr_eq(b, &backend)) {
        backends.remove(&plugin_id);
    }
}

async fn handle_host_request(app: &Arc<App>, plugin: &str, method: &str, p: Value) -> Result<Value> {
    let key = || p["key"].as_str().ok_or_else(|| anyhow!("missing key"));
    match method {
        "store.get" => app.store_get(plugin, key()?),
        "store.set" => app.store_set(plugin, key()?, p["value"].clone()).map(|_| Value::Null),
        "store.clear" => app.store_clear(plugin).map(|_| Value::Null),
        "secrets.get" => app.secret_get(plugin, key()?),
        "files.download" => crate::download::fetch(app, plugin, p).await,
        "net.request" => crate::net::request(app, plugin, p).await,
        _ => Err(anyhow!("unknown host method {method:?}")),
    }
}

pub async fn stop(app: &App, plugin_id: &str) {
    let b = app.backends.lock().await.remove(plugin_id);
    if let Some(b) = b {
        b.shutdown().await;
    }
}

pub async fn stop_all(app: &App) {
    let all: Vec<_> = app.backends.lock().await.drain().map(|(_, b)| b).collect();
    for b in all {
        b.shutdown().await;
    }
}

#[cfg(test)]
mod tests {
    //! These run the Python SDK's echo backend (sdk/python/tests/echo_backend.py) as a real
    //! child process, so they need `python` (Windows) or `python3` on PATH.
    use super::*;
    use crate::testing::{app, echo_plugin, manifest};

    #[test]
    fn python_placeholder_prefers_the_plugins_venv() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(resolve_program("node", dir.path()), "node", "other programs pass through");
        assert_eq!(resolve_program("{python}", dir.path()), if cfg!(windows) { "python" } else { "python3" });
        #[cfg(windows)]
        let venv = dir.path().join(".venv/Scripts/python.exe");
        #[cfg(not(windows))]
        let venv = dir.path().join(".venv/bin/python");
        std::fs::create_dir_all(venv.parent().unwrap()).unwrap();
        std::fs::write(&venv, b"").unwrap();
        assert_eq!(resolve_program("{python}", dir.path()), venv.to_string_lossy());
    }

    #[tokio::test]
    async fn calls_reach_the_backend_and_it_can_use_the_encrypted_store() {
        let f = echo_plugin("echo");
        f.app.store_set("echo", "x", json!("from the store")).unwrap();
        let b = get(&f.app, "echo").await.unwrap();
        let r = b.call("echo", json!({ "n": 1 })).await.unwrap();
        assert_eq!(r, json!({ "echo": { "n": 1 }, "x": "from the store" }));
        stop(&f.app, "echo").await;
    }

    #[tokio::test]
    async fn backend_errors_become_call_errors() {
        let f = echo_plugin("echo");
        let b = get(&f.app, "echo").await.unwrap();
        assert_eq!(b.call("boom", json!({})).await.unwrap_err().to_string(), "kaboom");
        assert!(b.call("no-such-method", json!({})).await.unwrap_err().to_string().contains("method not found"));
        assert!(b.call("echo", json!({})).await.is_ok(), "still usable after errors");
        stop(&f.app, "echo").await;
    }

    #[tokio::test]
    async fn initialize_carries_settings_and_changes_follow() {
        let f = echo_plugin("echo");
        let b = get(&f.app, "echo").await.unwrap();
        assert_eq!(b.call("settings", json!({})).await.unwrap(), json!({ "mode": "start" }), "secrets are not sent");
        let settings = f.app.set_setting("echo", "mode", json!("changed")).unwrap();
        b.notify("settings.changed", json!({ "settings": settings })).await.unwrap();
        assert_eq!(b.call("settings", json!({})).await.unwrap()["mode"], "changed");
        stop(&f.app, "echo").await;
    }

    #[tokio::test]
    async fn backends_read_secrets_on_request() {
        let f = echo_plugin("echo");
        f.app.secret_set("echo", "k", Some("sk-123".into())).unwrap();
        let b = get(&f.app, "echo").await.unwrap();
        assert_eq!(b.call("secret", json!({})).await.unwrap(), "sk-123");
        stop(&f.app, "echo").await;
    }

    #[tokio::test]
    async fn one_process_per_plugin_restarted_after_stop() {
        let f = echo_plugin("echo");
        let a = get(&f.app, "echo").await.unwrap();
        let b = get(&f.app, "echo").await.unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        stop(&f.app, "echo").await;
        assert!(f.app.backends.lock().await.is_empty());
        assert!(a.call("echo", json!({})).await.is_err(), "the stopped process is gone");
        let c = get(&f.app, "echo").await.unwrap();
        assert!(!Arc::ptr_eq(&a, &c));
        assert!(c.call("echo", json!({})).await.is_ok());
        stop_all(&f.app).await;
        assert!(f.app.backends.lock().await.is_empty());
    }

    #[tokio::test]
    async fn stderr_goes_to_the_plugins_log() {
        let f = echo_plugin("echo");
        let b = get(&f.app, "echo").await.unwrap();
        b.call("echo", json!({})).await.unwrap(); // the handler print()s, which the SDK sends to stderr
        stop(&f.app, "echo").await;
        let log = std::fs::read_to_string(f.app.plugin_dir("echo").join("backend.log")).unwrap();
        assert!(log.contains("stray print from handler"), "{log}");
    }

    #[tokio::test]
    async fn a_backend_that_dies_at_startup_is_reported_and_forgotten() {
        let m = manifest("dies", json!({ "backend": { "command": ["{python}", "-c", "import sys; sys.exit(3)"] } }));
        let f = app(&[m]);
        let e = get(&f.app, "dies").await.err().unwrap().to_string();
        assert!(e.contains("failed to initialize"), "{e}");
        assert!(f.app.backends.lock().await.is_empty());
    }

    #[tokio::test]
    async fn missing_or_unstartable_backends_are_errors() {
        let f = app(&[
            manifest("nobackend", json!({})),
            manifest("badexe", json!({ "backend": { "command": ["definitely-not-a-real-program-xyz"] } })),
        ]);
        assert!(get(&f.app, "nobackend").await.err().unwrap().to_string().contains("has no backend"));
        assert!(get(&f.app, "badexe").await.err().unwrap().to_string().contains("couldn't start"));
        assert!(get(&f.app, "ghost").await.is_err());
    }

    #[tokio::test]
    async fn host_requests_are_checked_like_ui_requests() {
        let f = app(&[manifest("nostore", json!({}))]);
        let e = handle_host_request(&f.app, "nostore", "store.get", json!({ "key": "k" })).await.unwrap_err();
        assert!(e.to_string().contains("storage permission"));
        assert!(
            handle_host_request(&f.app, "nostore", "store.set", json!({}))
                .await
                .unwrap_err()
                .to_string()
                .contains("missing key")
        );
        assert!(
            handle_host_request(&f.app, "nostore", "shell.exec", json!({}))
                .await
                .unwrap_err()
                .to_string()
                .contains("unknown host method")
        );
        let e = handle_host_request(&f.app, "nostore", "net.request", json!({ "endpoint": "x" })).await.unwrap_err();
        assert!(e.to_string().contains("declares no endpoint"));
        let e = handle_host_request(
            &f.app,
            "nostore",
            "files.download",
            json!({ "url": "https://x.example/a", "sha256": "0" }),
        )
        .await;
        assert!(e.unwrap_err().to_string().contains("no permission"));
    }
}
