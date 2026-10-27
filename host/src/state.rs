//! Everything the host persists, plus the shared app state.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::backend::Backend;
use crate::cdp::Cdp;
use crate::manifest::Plugin;
use crate::store::{write_atomic, SealedMap, Vault};

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    pub enabled: HashMap<String, bool>,
    pub relaunch_after_update: bool,
}

impl Default for HostConfig {
    fn default() -> Self {
        Self { enabled: HashMap::new(), relaunch_after_update: true }
    }
}

/// A user's yes to one plugin endpoint talking to one destination host (SPEC §5).
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Consent {
    pub plugin: String,
    pub endpoint: String,
    pub host: String,
    pub granted_at: String,
}

pub struct App {
    pub data_dir: PathBuf,
    pub sdk_dir: Option<PathBuf>,
    pub plugins: Vec<Plugin>,
    pub config: Mutex<HostConfig>,
    pub consents: Mutex<Vec<Consent>>,
    vault: OnceLock<Result<Vault, String>>,
    pub backends: tokio::sync::Mutex<HashMap<String, Arc<Backend>>>,
    pub cdp: Mutex<Option<Arc<Cdp>>>,
    pub contexts: Mutex<HashSet<i64>>,
    /// Held across every read-modify-write of a plugin's files, which requests from the UI and
    /// the backend would otherwise race on.
    files: Mutex<()>,
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &PathBuf) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(path: &PathBuf, value: &T) -> Result<()> {
    write_atomic(path, &serde_json::to_vec_pretty(value)?)
}

impl App {
    pub fn new(data_dir: PathBuf, sdk_dir: Option<PathBuf>, plugins: Vec<Plugin>) -> Self {
        let config = read_json(&data_dir.join("harmonic.json"));
        let consents = read_json(&data_dir.join("consents.json"));
        Self {
            data_dir,
            sdk_dir,
            plugins,
            config: Mutex::new(config),
            consents: Mutex::new(consents),
            vault: OnceLock::new(),
            backends: tokio::sync::Mutex::new(HashMap::new()),
            cdp: Mutex::new(None),
            contexts: Mutex::new(HashSet::new()),
            files: Mutex::new(()),
        }
    }

    pub fn plugin(&self, id: &str) -> Result<&Plugin> {
        self.plugins.iter().find(|p| p.manifest.id == id).ok_or_else(|| anyhow!("unknown plugin {id:?}"))
    }

    pub fn plugin_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join("plugins").join(id)
    }

    // ---- host config ----
    pub fn is_enabled(&self, id: &str) -> bool {
        // Bundled plugins are on until the user turns them off.
        *self.config.lock().unwrap().enabled.get(id).unwrap_or(&true)
    }

    pub fn save_config(&self) -> Result<()> {
        write_json(&self.data_dir.join("harmonic.json"), &*self.config.lock().unwrap())
    }

    // ---- plain settings (never secrets, never message content) ----
    fn settings_path(&self, id: &str) -> PathBuf {
        self.plugin_dir(id).join("settings.json")
    }

    pub fn saved_settings(&self, id: &str) -> Map<String, Value> {
        read_json(&self.settings_path(id))
    }

    pub fn settings(&self, id: &str) -> Result<Map<String, Value>> {
        Ok(self.plugin(id)?.effective_settings(&self.saved_settings(id)))
    }

    pub fn set_setting(&self, id: &str, key: &str, value: Value) -> Result<Map<String, Value>> {
        let plugin = self.plugin(id)?;
        if !plugin.has_setting(key) || plugin.is_secret(key) {
            return Err(anyhow!("{id} has no plain setting {key:?}"));
        }
        let _guard = self.files.lock().unwrap();
        let mut saved = self.saved_settings(id);
        saved.insert(key.into(), value);
        write_json(&self.settings_path(id), &saved)?;
        Ok(plugin.effective_settings(&saved))
    }

    // ---- encrypted store and secrets ----
    pub fn vault(&self) -> Result<&Vault> {
        self.vault
            .get_or_init(|| Vault::open().map_err(|e| format!("{e:#}")))
            .as_ref()
            .map_err(|e| anyhow!("encrypted storage unavailable: {e}"))
    }

    fn sealed(&self, id: &str, name: &str) -> SealedMap {
        SealedMap::new(self.plugin_dir(id).join(name))
    }

    fn require_storage(&self, id: &str) -> Result<()> {
        if self.plugin(id)?.manifest.permissions.storage {
            Ok(())
        } else {
            Err(anyhow!("{id} did not declare the storage permission"))
        }
    }

    pub fn store_get(&self, id: &str, key: &str) -> Result<Value> {
        self.require_storage(id)?;
        Ok(self.sealed(id, "store.bin").load(self.vault()?)?.remove(key).unwrap_or(Value::Null))
    }

    pub fn store_set(&self, id: &str, key: &str, value: Value) -> Result<()> {
        self.require_storage(id)?;
        let vault = self.vault()?;
        let _guard = self.files.lock().unwrap();
        let file = self.sealed(id, "store.bin");
        let mut map = file.load(vault)?;
        if value.is_null() {
            map.remove(key);
        } else {
            map.insert(key.into(), value);
        }
        file.save(vault, &map)
    }

    pub fn store_clear(&self, id: &str) -> Result<()> {
        self.require_storage(id)?;
        let _guard = self.files.lock().unwrap();
        self.sealed(id, "store.bin").clear()
    }

    pub fn secret_get(&self, id: &str, key: &str) -> Result<Value> {
        let file = self.sealed(id, "secrets.bin");
        Ok(file.load(self.vault()?)?.remove(key).unwrap_or(Value::Null))
    }

    pub fn secret_set(&self, id: &str, key: &str, value: Option<String>) -> Result<()> {
        if !self.plugin(id)?.is_secret(key) {
            return Err(anyhow!("{id} has no secret setting {key:?}"));
        }
        let vault = self.vault()?;
        let _guard = self.files.lock().unwrap();
        let file = self.sealed(id, "secrets.bin");
        let mut map = file.load(vault)?;
        match value {
            Some(v) if !v.is_empty() => map.insert(key.into(), Value::String(v)),
            _ => map.remove(key),
        };
        file.save(vault, &map)
    }

    /// Which secrets are set. The values never go back to the UI.
    pub fn secrets_set(&self, id: &str) -> Vec<String> {
        let Ok(vault) = self.vault() else { return vec![] };
        self.sealed(id, "secrets.bin").load(vault).map(|m| m.keys().cloned().collect()).unwrap_or_default()
    }

    // ---- consent ----
    pub fn has_consent(&self, plugin: &str, endpoint: &str, host: &str) -> bool {
        self.consents
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.plugin == plugin && c.endpoint == endpoint && c.host.eq_ignore_ascii_case(host))
    }

    pub fn consents_for(&self, plugin: &str) -> Vec<Consent> {
        self.consents.lock().unwrap().iter().filter(|c| c.plugin == plugin).cloned().collect()
    }

    pub fn grant(&self, plugin: &str, endpoint: &str, host: &str) -> Result<()> {
        if self.plugin(plugin)?.endpoint(endpoint).is_none() {
            return Err(anyhow!("{plugin} declares no endpoint {endpoint:?}"));
        }
        if !self.has_consent(plugin, endpoint, host) {
            let mut consents = self.consents.lock().unwrap();
            consents.push(Consent {
                plugin: plugin.into(),
                endpoint: endpoint.into(),
                host: host.to_ascii_lowercase(),
                granted_at: chrono::Local::now().to_rfc3339(),
            });
            write_json(&self.data_dir.join("consents.json"), &*consents)?;
        }
        log::info!("consent granted: {plugin}/{endpoint} -> {host}");
        Ok(())
    }

    pub fn revoke(&self, plugin: &str, endpoint: &str, host: &str) -> Result<()> {
        let mut consents = self.consents.lock().unwrap();
        consents.retain(|c| !(c.plugin == plugin && c.endpoint == endpoint && c.host.eq_ignore_ascii_case(host)));
        write_json(&self.data_dir.join("consents.json"), &*consents)?;
        log::info!("consent revoked: {plugin}/{endpoint} -> {host}");
        Ok(())
    }
}
