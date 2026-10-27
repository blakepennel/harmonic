//! plugin.json (SPEC §4). The host reads only what it enforces; the runtime gets the raw JSON.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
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
