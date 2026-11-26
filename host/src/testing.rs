//! Test fixtures: plugins from inline manifests, a throwaway data folder, and a vault whose key
//! never reaches the OS keystore.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::manifest::Plugin;
use crate::state::App;
use crate::store::Vault;

/// Writes `plugin.json` (and any extra files) into `<root>/<id>/` and returns the folder.
pub fn write_plugin(root: &Path, manifest: &Value, files: &[(&str, &str)]) -> PathBuf {
    let dir = root.join(manifest["id"].as_str().unwrap_or("unnamed"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("plugin.json"), serde_json::to_vec_pretty(manifest).unwrap()).unwrap();
    for (name, text) in files {
        let path = dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

/// A minimal valid manifest, with `extra` merged over it.
pub fn manifest(id: &str, extra: Value) -> Value {
    let mut m = json!({ "manifest_version": 1, "id": id, "name": format!("Plugin {id}"), "version": "1.0.0" });
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        m[k] = v;
    }
    m
}

/// A manifest exercising every setting type, storage, and a network endpoint.
pub fn full_manifest(id: &str) -> Value {
    manifest(
        id,
        json!({
            "permissions": {
                "storage": true,
                "downloads": ["https://models.example.com/"],
                "network": { "endpoints": [
                    { "id": "api", "purpose": "transcribe online", "data": ["audio"], "url_setting": "api_url" },
                    { "id": "fixed", "purpose": "check", "data": ["nothing"], "url": "https://fixed.example.com/v1" }
                ] }
            },
            "settings": [
                { "key": "provider", "type": "select", "default": "local" },
                { "key": "api_url", "type": "text", "default": "" },
                { "key": "beam", "type": "segmented", "default": 5 },
                { "key": "remember", "type": "toggle", "default": true },
                { "key": "threads", "type": "number", "default": 0 },
                { "key": "api_key", "type": "secret" },
                { "key": "clear", "type": "action" }
            ]
        }),
    )
}

pub struct Fixture {
    pub app: Arc<App>,
    /// Holds the temp folders alive for the test's duration.
    pub tmp: TempDir,
}

impl Fixture {
    pub fn data_dir(&self) -> PathBuf {
        self.tmp.path().join("data")
    }

    /// A second `App` over the same data folder, as after a restart.
    pub fn reopen(&self) -> App {
        let plugins = crate::manifest::discover(&[self.tmp.path().join("plugins")]);
        App::new(self.data_dir(), None, plugins)
    }
}

/// An `App` with these plugins installed. Each entry is (manifest, extra files).
pub fn app_with(plugins: &[(Value, Vec<(&str, &str)>)]) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("plugins");
    let loaded: Vec<Plugin> =
        plugins.iter().map(|(m, files)| Plugin::load(&write_plugin(&root, m, files)).unwrap()).collect();
    let app = App::new(tmp.path().join("data"), None, loaded);
    app.set_vault(Vault::ephemeral());
    Fixture { app: Arc::new(app), tmp }
}

/// A local HTTP server that answers one request with `status` and `body`, and hands back the raw
/// request it received (head and body).
pub async fn http_once(
    status: u16,
    headers: &[(&str, &str)],
    body: &'static [u8],
) -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    let task = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut req = Vec::new();
        let mut buf = [0u8; 8192];
        // Read the head, then exactly Content-Length bytes of body.
        loop {
            let n = sock.read(&mut buf).await.unwrap();
            req.extend_from_slice(&buf[..n]);
            if let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&req[..end]).to_ascii_lowercase();
                let len = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                while req.len() < end + 4 + len {
                    let n = sock.read(&mut buf).await.unwrap();
                    req.extend_from_slice(&buf[..n]);
                }
                break;
            }
            if n == 0 {
                break;
            }
        }
        let head = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n", body.len());
        sock.write_all(head.as_bytes()).await.unwrap();
        sock.write_all(body).await.unwrap();
        sock.flush().await.unwrap();
        req
    });
    (port, task)
}

/// A plugin whose backend is the Python SDK's echo backend (sdk/python/tests/echo_backend.py),
/// run as a real child process. Needs `python` (Windows) or `python3` on PATH.
pub fn echo_plugin(id: &str) -> Fixture {
    let echo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../sdk/python/tests/echo_backend.py");
    let m = manifest(
        id,
        json!({
            "backend": { "command": ["{python}", echo.canonicalize().unwrap()] },
            "permissions": { "storage": true },
            "settings": [{ "key": "mode", "type": "text", "default": "start" }, { "key": "k", "type": "secret" }]
        }),
    );
    app(&[m])
}

pub fn app(manifests: &[Value]) -> Fixture {
    app_with(&manifests.iter().map(|m| (m.clone(), vec![])).collect::<Vec<_>>())
}
