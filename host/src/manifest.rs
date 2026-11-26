//! plugin.json (SPEC §4). The host reads only what it enforces; the runtime gets the raw JSON.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub ui: Option<Ui>,
    #[serde(default)]
    pub backend: Option<BackendSpec>,
    #[serde(default)]
    pub permissions: Permissions,
    #[serde(default)]
    pub settings: Vec<Setting>,
}

#[derive(Debug, Deserialize)]
pub struct Ui {
    pub script: String,
}

#[derive(Debug, Deserialize)]
pub struct BackendSpec {
    pub command: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Permissions {
    #[serde(default)]
    pub storage: bool,
    /// HTTPS URL prefixes the plugin may fetch pinned files from.
    #[serde(default)]
    pub downloads: Vec<String>,
    #[serde(default)]
    pub network: Option<Network>,
}

#[derive(Debug, Deserialize)]
pub struct Network {
    #[serde(default)]
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Deserialize)]
pub struct Endpoint {
    pub id: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub url_setting: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Setting {
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub default: Value,
}

pub struct Plugin {
    pub manifest: Manifest,
    pub raw: Value,
    pub dir: PathBuf,
}

impl Plugin {
    pub fn load(dir: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(dir.join("plugin.json")).context("reading plugin.json")?;
        let raw: Value = serde_json::from_str(&text).context("parsing plugin.json")?;
        let manifest: Manifest = serde_json::from_value(raw.clone()).context("invalid plugin.json")?;
        if manifest.manifest_version != 1 {
            bail!("unsupported manifest_version {}", manifest.manifest_version);
        }
        let id_ok = (3..=40).contains(&manifest.id.len())
            && manifest.id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !id_ok {
            bail!("invalid plugin id {:?}", manifest.id);
        }
        Ok(Self { manifest, raw, dir: dir.to_path_buf() })
    }

    pub fn supports_this_platform(&self) -> bool {
        self.manifest.platforms.is_empty() || self.manifest.platforms.iter().any(|p| p == crate::PLATFORM)
    }

    pub fn is_secret(&self, key: &str) -> bool {
        self.manifest.settings.iter().any(|s| s.key == key && s.kind == "secret")
    }

    pub fn has_setting(&self, key: &str) -> bool {
        self.manifest.settings.iter().any(|s| s.key == key && s.kind != "action")
    }

    /// Saved values layered over the manifest defaults, secrets excluded.
    pub fn effective_settings(&self, saved: &Map<String, Value>) -> Map<String, Value> {
        self.manifest
            .settings
            .iter()
            .filter(|s| s.kind != "secret" && s.kind != "action")
            .map(|s| (s.key.clone(), saved.get(&s.key).cloned().unwrap_or_else(|| s.default.clone())))
            .collect()
    }

    pub fn endpoint(&self, id: &str) -> Option<&Endpoint> {
        self.manifest.permissions.network.as_ref()?.endpoints.iter().find(|e| e.id == id)
    }
}

/// Plugin folders found under each root (first occurrence of an id wins).
pub fn discover(roots: &[PathBuf]) -> Vec<Plugin> {
    let mut out: Vec<Plugin> = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else { continue };
        for entry in entries.flatten() {
            let dir = entry.path();
            if !dir.join("plugin.json").exists() {
                continue;
            }
            match Plugin::load(&dir) {
                Ok(p) if out.iter().any(|q| q.manifest.id == p.manifest.id) => {
                    log::warn!("skipping duplicate plugin {} at {}", p.manifest.id, dir.display())
                }
                Ok(p) if !p.supports_this_platform() => {
                    log::info!("skipping {}: not supported on {}", p.manifest.id, crate::PLATFORM)
                }
                Ok(p) => out.push(p),
                Err(e) => log::error!("skipping plugin at {}: {e:#}", dir.display()),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{full_manifest, manifest, write_plugin};
    use serde_json::json;

    fn load(m: Value) -> Result<Plugin> {
        let tmp = tempfile::tempdir().unwrap();
        Plugin::load(&write_plugin(tmp.path(), &m, &[]))
    }

    #[test]
    fn loads_a_minimal_manifest_with_defaults() {
        let p = load(manifest("hello", json!({}))).unwrap();
        assert_eq!(p.manifest.id, "hello");
        assert!(p.manifest.ui.is_none() && p.manifest.backend.is_none());
        assert!(!p.manifest.permissions.storage);
        assert!(p.manifest.permissions.network.is_none() && p.manifest.permissions.downloads.is_empty());
        assert!(p.supports_this_platform(), "no platforms listed means every platform");
        assert_eq!(p.raw["name"], "Plugin hello", "the raw JSON is kept for the runtime");
    }

    #[test]
    fn rejects_other_manifest_versions() {
        let err = load(manifest("hello", json!({ "manifest_version": 2 }))).err().unwrap();
        assert!(format!("{err:#}").contains("manifest_version 2"));
    }

    #[test]
    fn validates_plugin_ids() {
        for good in ["abc", "a-b-c", "transcribe", "x1y2z3", &"a".repeat(40)] {
            assert!(load(manifest(good, json!({}))).is_ok(), "{good}");
        }
        for bad in ["ab", "Transcribe", "my_plugin", "dots.here", "spa ce", "ünï", &"a".repeat(41)] {
            let mut m = manifest("placeholder", json!({}));
            m["id"] = json!(bad);
            assert!(load(m).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn reports_missing_and_malformed_files() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(format!("{:#}", Plugin::load(tmp.path()).err().unwrap()).contains("reading plugin.json"));
        std::fs::write(tmp.path().join("plugin.json"), "{ not json").unwrap();
        assert!(format!("{:#}", Plugin::load(tmp.path()).err().unwrap()).contains("parsing plugin.json"));
        std::fs::write(tmp.path().join("plugin.json"), r#"{"manifest_version": 1, "id": "abc"}"#).unwrap();
        assert!(format!("{:#}", Plugin::load(tmp.path()).err().unwrap()).contains("invalid plugin.json"));
    }

    #[test]
    fn platform_filter() {
        let p = load(manifest("pick", json!({ "platforms": [crate::PLATFORM] }))).unwrap();
        assert!(p.supports_this_platform());
        let p = load(manifest("pick", json!({ "platforms": ["plan9"] }))).unwrap();
        assert!(!p.supports_this_platform());
    }

    #[test]
    fn classifies_settings() {
        let p = load(full_manifest("full")).unwrap();
        assert!(p.is_secret("api_key"));
        assert!(!p.is_secret("provider"));
        assert!(p.has_setting("provider") && p.has_setting("api_key"));
        assert!(!p.has_setting("clear"), "actions are buttons, not stored values");
        assert!(!p.has_setting("nope"));
    }

    #[test]
    fn effective_settings_layer_saved_values_over_defaults() {
        let p = load(full_manifest("full")).unwrap();
        let saved: Map<String, Value> =
            serde_json::from_value(json!({ "provider": "api", "api_key": "leaked?", "unknown": 1 })).unwrap();
        let s = p.effective_settings(&saved);
        assert_eq!(s["provider"], "api");
        assert_eq!(s["beam"], 5);
        assert_eq!(s["remember"], true);
        assert!(!s.contains_key("api_key"), "secrets never appear in settings");
        assert!(!s.contains_key("clear"), "actions have no value");
        assert!(!s.contains_key("unknown"), "only declared settings");
    }

    #[test]
    fn finds_endpoints() {
        let p = load(full_manifest("full")).unwrap();
        assert_eq!(p.endpoint("api").unwrap().url_setting.as_deref(), Some("api_url"));
        assert_eq!(p.endpoint("fixed").unwrap().url.as_deref(), Some("https://fixed.example.com/v1"));
        assert!(p.endpoint("missing").is_none());
        assert!(load(manifest("none", json!({}))).unwrap().endpoint("api").is_none());
    }

    #[test]
    fn discover_skips_bad_foreign_and_duplicate_plugins() {
        let tmp = tempfile::tempdir().unwrap();
        let (first, second) = (tmp.path().join("bundled"), tmp.path().join("user"));
        write_plugin(&first, &manifest("alpha", json!({ "version": "1.0.0" })), &[]);
        write_plugin(&second, &manifest("alpha", json!({ "version": "9.9.9" })), &[]);
        write_plugin(&second, &manifest("beta", json!({})), &[]);
        write_plugin(&second, &manifest("other-os", json!({ "platforms": ["plan9"] })), &[]);
        let broken = second.join("broken");
        std::fs::create_dir_all(&broken).unwrap();
        std::fs::write(broken.join("plugin.json"), "nope").unwrap();
        std::fs::create_dir_all(second.join("not-a-plugin")).unwrap();

        let found = discover(&[first, second, tmp.path().join("missing-root")]);
        let ids: Vec<_> = found.iter().map(|p| (p.manifest.id.as_str(), p.manifest.version.as_str())).collect();
        assert!(ids.contains(&("alpha", "1.0.0")), "the first root wins: {ids:?}");
        assert!(ids.contains(&("beta", "1.0.0")));
        assert_eq!(ids.len(), 2, "{ids:?}");
    }
}
