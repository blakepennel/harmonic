//! Pinned downloads (SPEC §5, `downloads`). The only way a plugin gets files from the internet
//! without the consent flow: from a source it declared, over HTTPS, matching a pinned SHA-256,
//! saved inside its own data folder.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::state::App;

/// `dest` as a path inside the plugin's data folder, refusing anything that could escape it.
fn inside(root: &Path, dest: &str) -> Result<PathBuf> {
    let rel = Path::new(dest);
    if dest.is_empty() || dest.contains(':') || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        bail!("download destination must be a relative path inside the plugin's folder");
    }
    Ok(root.join(rel))
}

pub async fn fetch(app: &App, plugin: &str, p: Value) -> Result<Value> {
    let url = p["url"].as_str().ok_or_else(|| anyhow!("missing url"))?;
    let sha256 = p["sha256"].as_str().ok_or_else(|| anyhow!("missing sha256"))?.to_ascii_lowercase();
    let sources = &app.plugin(plugin)?.manifest.permissions.downloads;
    if !url.starts_with("https://") || !sources.iter().any(|s| s.starts_with("https://") && url.starts_with(s.as_str())) {
        bail!("{plugin} has no permission to download from {url}");
    }
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("sha256 must be 64 hex characters");
    }
    let path = inside(&app.plugin_dir(plugin), p["dest"].as_str().unwrap_or_default())?;
    if path.exists() {
        return Ok(json!({ "path": path }));
    }
    if let Some(dir) = path.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }

    log::info!("{plugin}: downloading {url}");
    let client = reqwest::Client::builder().connect_timeout(Duration::from_secs(30)).build()?;
    let mut resp = client.get(url).send().await?.error_for_status()?;
    let part = path.with_extension("part");
    let mut file = tokio::fs::File::create(&part).await?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = resp.chunk().await? {
        hasher.update(&chunk);
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    drop(file);
    if hex(&hasher.finalize()) != sha256 {
        let _ = tokio::fs::remove_file(&part).await;
        bail!("{} failed its integrity check and was deleted", path.file_name().unwrap_or_default().to_string_lossy());
    }
    tokio::fs::rename(&part, &path).await?;
    Ok(json!({ "path": path }))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_stay_inside() {
        let root = Path::new("/data/plugins/x");
        assert!(inside(root, "models/small/a.onnx").is_ok());
        for bad in ["", "../escape", "models/../../escape", "/abs", "C:/abs"] {
            assert!(inside(root, bad).is_err(), "{bad}");
        }
    }
}
