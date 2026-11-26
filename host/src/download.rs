//! Pinned downloads (SPEC §5, `downloads`). The only way a plugin gets files from the internet
//! without the consent flow: from a source it declared, over HTTPS, matching a pinned SHA-256,
//! saved inside its own data folder.

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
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
    if !url.starts_with("https://") || !sources.iter().any(|s| s.starts_with("https://") && url.starts_with(s.as_str()))
    {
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
    commit(&part, &path, &hex(&hasher.finalize()), &sha256).await?;
    Ok(json!({ "path": path }))
}

/// Moves a finished download into place if its hash matches, and deletes it if it doesn't, so a
/// file that failed the check can never be loaded.
async fn commit(part: &Path, path: &Path, actual: &str, expected: &str) -> Result<()> {
    if actual != expected {
        let _ = tokio::fs::remove_file(part).await;
        bail!("{} failed its integrity check and was deleted", path.file_name().unwrap_or_default().to_string_lossy());
    }
    tokio::fs::rename(part, path).await?;
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app, full_manifest, manifest};

    const SHA: &str = "4cbe7b22fa9026b843b60a68640c747de05bafb1a11b57edc0e66c232d9f33a9";

    #[test]
    fn destinations_stay_inside() {
        let root = Path::new("/data/plugins/x");
        assert_eq!(inside(root, "models/small/a.onnx").unwrap(), root.join("models/small/a.onnx"));
        // A `.` in the middle is dropped by Path::components, so it can't lead anywhere.
        assert_eq!(inside(root, "models/./a").unwrap(), root.join("models/a"));
        for bad in ["", "../escape", "models/../../escape", "/abs", "C:/abs", "C:rel", "./models/a"] {
            assert!(inside(root, bad).is_err(), "{bad}");
        }
        #[cfg(windows)]
        for bad in ["\\\\server\\share\\x", "\\abs", "models\\..\\..\\x"] {
            assert!(inside(root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0x00, 0x0f, 0xab, 0xff]), "000fabff");
        assert_eq!(hex(&Sha256::digest(b"")), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    }

    async fn fetch_err(f: &crate::testing::Fixture, plugin: &str, p: Value) -> String {
        format!("{:#}", fetch(&f.app, plugin, p).await.expect_err("expected an error"))
    }

    #[tokio::test]
    async fn only_from_declared_https_sources() {
        let f = app(&[full_manifest("full"), manifest("plain", json!({}))]);
        let dl = |url: &str| json!({ "url": url, "sha256": SHA, "dest": "models/a.onnx" });
        for url in [
            "http://models.example.com/a.onnx",          // not HTTPS
            "https://evil.example.com/a.onnx",           // undeclared host
            "https://models.example.com.evil.example/a", // prefix look-alike
            "https://models.example.co/a.onnx",
        ] {
            assert!(fetch_err(&f, "full", dl(url)).await.contains("no permission to download"), "{url}");
        }
        assert!(fetch_err(&f, "plain", dl("https://models.example.com/a.onnx")).await.contains("no permission"));
    }

    #[tokio::test]
    async fn http_sources_in_a_manifest_are_ignored() {
        let m = manifest("loose", json!({ "permissions": { "downloads": ["http://models.example.com/"] } }));
        let f = app(&[m]);
        let p = json!({ "url": "http://models.example.com/a", "sha256": SHA, "dest": "a" });
        assert!(fetch_err(&f, "loose", p).await.contains("no permission"));
    }

    #[tokio::test]
    async fn requires_a_well_formed_hash_and_safe_destination() {
        let f = app(&[full_manifest("full")]);
        let url = "https://models.example.com/a.onnx";
        assert!(fetch_err(&f, "full", json!({ "url": url, "dest": "a" })).await.contains("missing sha256"));
        assert!(fetch_err(&f, "full", json!({ "sha256": SHA, "dest": "a" })).await.contains("missing url"));
        for bad in ["abc", &"g".repeat(64), &"a".repeat(63)] {
            let e = fetch_err(&f, "full", json!({ "url": url, "sha256": bad, "dest": "a" })).await;
            assert!(e.contains("64 hex"), "{bad}: {e}");
        }
        let e = fetch_err(&f, "full", json!({ "url": url, "sha256": SHA, "dest": "../../outside" })).await;
        assert!(e.contains("inside the plugin's folder"), "{e}");
    }

    #[tokio::test]
    async fn an_existing_file_is_reused_without_downloading() {
        let f = app(&[full_manifest("full")]);
        let path = f.app.plugin_dir("full").join("models/a.onnx");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"cached").unwrap();
        // The host is unreachable: success proves no request was made.
        let r = fetch(&f.app, "full", json!({ "url": "https://models.example.com/a.onnx", "sha256": SHA.to_uppercase(), "dest": "models/a.onnx" }))
            .await
            .unwrap();
        assert_eq!(r["path"], json!(path));
    }

    #[tokio::test]
    async fn commit_keeps_matching_files_and_deletes_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let (part, path) = (dir.path().join("m.part"), dir.path().join("m.onnx"));
        std::fs::write(&part, b"tampered").unwrap();
        let e = commit(&part, &path, "00", SHA).await.err().unwrap();
        assert!(e.to_string().contains("m.onnx failed its integrity check"));
        assert!(!part.exists() && !path.exists(), "a bad download is gone, not left to be loaded");

        std::fs::write(&part, b"good").unwrap();
        commit(&part, &path, SHA, SHA).await.unwrap();
        assert!(!part.exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"good");
    }
}
