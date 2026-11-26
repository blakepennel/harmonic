//! Everything the host persists, plus the shared app state.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::backend::Backend;
use crate::cdp::Cdp;
use crate::manifest::Plugin;
use crate::store::{SealedMap, Vault, write_atomic};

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

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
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
    #[cfg(test)]
    pub fn set_vault(&self, vault: Vault) {
        let _ = self.vault.set(Ok(vault));
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{app, full_manifest, manifest};
    use serde_json::json;

    #[test]
    fn plugins_are_on_until_turned_off_and_that_persists() {
        let f = app(&[manifest("alpha", json!({}))]);
        assert!(f.app.is_enabled("alpha"));
        assert!(f.app.is_enabled("never-heard-of"), "bundled plugins default to on");
        f.app.config.lock().unwrap().enabled.insert("alpha".into(), false);
        f.app.config.lock().unwrap().relaunch_after_update = false;
        f.app.save_config().unwrap();
        let again = f.reopen();
        assert!(!again.is_enabled("alpha"));
        assert!(!again.config.lock().unwrap().relaunch_after_update);
    }

    #[test]
    fn host_config_defaults_survive_a_corrupt_file() {
        let f = app(&[]);
        std::fs::create_dir_all(f.data_dir()).unwrap();
        std::fs::write(f.data_dir().join("harmonic.json"), "garbage").unwrap();
        std::fs::write(f.data_dir().join("consents.json"), "[{").unwrap();
        let again = f.reopen();
        assert!(again.config.lock().unwrap().relaunch_after_update);
        assert!(again.consents.lock().unwrap().is_empty());
    }

    #[test]
    fn unknown_plugins_are_errors() {
        let f = app(&[]);
        assert!(f.app.plugin("ghost").is_err());
        assert!(f.app.settings("ghost").is_err());
        assert!(f.app.set_setting("ghost", "k", json!(1)).is_err());
    }

    #[test]
    fn settings_default_then_persist() {
        let f = app(&[full_manifest("full")]);
        assert_eq!(f.app.settings("full").unwrap()["provider"], "local");
        let after = f.app.set_setting("full", "provider", json!("api")).unwrap();
        assert_eq!(after["provider"], "api");
        assert_eq!(after["beam"], 5, "the returned map is complete, defaults included");
        assert_eq!(f.reopen().settings("full").unwrap()["provider"], "api");
        let on_disk: Value =
            serde_json::from_slice(&std::fs::read(f.app.plugin_dir("full").join("settings.json")).unwrap()).unwrap();
        assert_eq!(on_disk, json!({ "provider": "api" }), "only changed values are written");
    }

    #[test]
    fn set_setting_refuses_secrets_actions_and_undeclared_keys() {
        let f = app(&[full_manifest("full")]);
        for key in ["api_key", "clear", "undeclared"] {
            assert!(f.app.set_setting("full", key, json!("x")).is_err(), "{key}");
        }
        assert!(!f.app.plugin_dir("full").join("settings.json").exists());
    }

    #[test]
    fn concurrent_setting_writes_all_land() {
        // Requests from the UI and the backend arrive on different tasks; none may be lost.
        let keys = ["provider", "api_url", "beam", "remember", "threads"];
        let f = app(&[full_manifest("full")]);
        std::thread::scope(|s| {
            for (i, key) in keys.iter().enumerate() {
                let a = f.app.clone();
                s.spawn(move || {
                    for n in 0..20 {
                        a.set_setting("full", key, json!(format!("{i}-{n}"))).unwrap();
                    }
                });
            }
        });
        let saved = f.app.saved_settings("full");
        for (i, key) in keys.iter().enumerate() {
            assert_eq!(saved[*key], json!(format!("{i}-19")), "{key}");
        }
    }

    #[test]
    fn store_requires_the_storage_permission() {
        let f = app(&[manifest("nostore", json!({}))]);
        let errors = [
            f.app.store_get("nostore", "k").err(),
            f.app.store_set("nostore", "k", json!(1)).err(),
            f.app.store_clear("nostore").err(),
        ];
        for e in errors {
            assert!(format!("{:#}", e.unwrap()).contains("storage permission"));
        }
    }

    #[test]
    fn store_set_get_delete_clear() {
        let f = app(&[full_manifest("full")]);
        assert_eq!(f.app.store_get("full", "k").unwrap(), Value::Null);
        f.app.store_set("full", "k", json!({ "text": "hola", "n": [1, 2] })).unwrap();
        f.app.store_set("full", "other", json!(true)).unwrap();
        assert_eq!(f.app.store_get("full", "k").unwrap(), json!({ "text": "hola", "n": [1, 2] }));
        f.app.store_set("full", "k", Value::Null).unwrap();
        assert_eq!(f.app.store_get("full", "k").unwrap(), Value::Null, "setting null deletes");
        assert_eq!(f.app.store_get("full", "other").unwrap(), json!(true));
        f.app.store_clear("full").unwrap();
        assert_eq!(f.app.store_get("full", "other").unwrap(), Value::Null);
    }

    #[test]
    fn store_is_encrypted_and_per_plugin() {
        let f = app(&[full_manifest("one"), full_manifest("two")]);
        f.app.store_set("one", "k", json!("private transcript")).unwrap();
        assert_eq!(f.app.store_get("two", "k").unwrap(), Value::Null);
        let raw = std::fs::read(f.app.plugin_dir("one").join("store.bin")).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"private"));
        f.app.store_clear("two").unwrap();
        assert_eq!(f.app.store_get("one", "k").unwrap(), json!("private transcript"));
    }

    #[test]
    fn concurrent_store_writes_all_land() {
        let f = app(&[full_manifest("full")]);
        std::thread::scope(|s| {
            for t in 0..4 {
                let a = f.app.clone();
                s.spawn(move || {
                    for n in 0..10 {
                        a.store_set("full", &format!("t{t}-{n}"), json!(n)).unwrap();
                    }
                });
            }
        });
        for t in 0..4 {
            for n in 0..10 {
                assert_eq!(f.app.store_get("full", &format!("t{t}-{n}")).unwrap(), json!(n));
            }
        }
    }

    #[test]
    fn secrets_are_encrypted_and_never_in_settings() {
        let f = app(&[full_manifest("full")]);
        assert!(f.app.secret_set("full", "provider", Some("x".into())).is_err(), "not a secret field");
        assert!(f.app.secrets_set("full").is_empty());
        f.app.secret_set("full", "api_key", Some("sk-test-123".into())).unwrap();
        assert_eq!(f.app.secrets_set("full"), vec!["api_key".to_string()]);
        assert_eq!(f.app.secret_get("full", "api_key").unwrap(), json!("sk-test-123"));
        let raw = std::fs::read(f.app.plugin_dir("full").join("secrets.bin")).unwrap();
        assert!(!raw.windows(11).any(|w| w == b"sk-test-123"));
        assert!(!f.app.settings("full").unwrap().contains_key("api_key"));

        f.app.secret_set("full", "api_key", Some(String::new())).unwrap();
        assert!(f.app.secrets_set("full").is_empty(), "an empty value removes the secret");
        f.app.secret_set("full", "api_key", Some("again".into())).unwrap();
        f.app.secret_set("full", "api_key", None).unwrap();
        assert_eq!(f.app.secret_get("full", "api_key").unwrap(), Value::Null);
    }

    #[test]
    fn clearing_the_store_keeps_secrets() {
        let f = app(&[full_manifest("full")]);
        f.app.secret_set("full", "api_key", Some("keep".into())).unwrap();
        f.app.store_clear("full").unwrap();
        assert_eq!(f.app.secret_get("full", "api_key").unwrap(), json!("keep"));
    }

    #[test]
    fn consent_is_per_plugin_endpoint_and_host() {
        let f = app(&[full_manifest("one"), full_manifest("two")]);
        assert!(!f.app.has_consent("one", "api", "api.example.com"));
        f.app.grant("one", "api", "API.Example.com").unwrap();
        assert!(f.app.has_consent("one", "api", "api.example.com"), "hosts compare case-insensitively");
        assert!(!f.app.has_consent("one", "api", "evil.example.com"));
        assert!(!f.app.has_consent("one", "fixed", "api.example.com"));
        assert!(!f.app.has_consent("two", "api", "api.example.com"));
        assert_eq!(f.app.consents_for("one")[0].host, "api.example.com", "stored lowercase");
        assert!(f.app.consents_for("two").is_empty());
    }

    #[test]
    fn grant_is_idempotent_validated_and_persisted() {
        let f = app(&[full_manifest("one")]);
        assert!(f.app.grant("one", "undeclared", "h.example").is_err());
        assert!(f.app.grant("ghost", "api", "h.example").is_err());
        f.app.grant("one", "api", "h.example").unwrap();
        f.app.grant("one", "api", "H.EXAMPLE").unwrap();
        assert_eq!(f.app.consents_for("one").len(), 1);
        assert!(chrono::DateTime::parse_from_rfc3339(&f.app.consents_for("one")[0].granted_at).is_ok());
        assert!(f.reopen().has_consent("one", "api", "h.example"), "consent survives a restart");
    }

    #[test]
    fn revoke_removes_only_that_grant() {
        let f = app(&[full_manifest("one")]);
        f.app.grant("one", "api", "a.example").unwrap();
        f.app.grant("one", "api", "b.example").unwrap();
        f.app.grant("one", "fixed", "a.example").unwrap();
        f.app.revoke("one", "api", "A.example").unwrap();
        assert!(!f.app.has_consent("one", "api", "a.example"));
        assert!(f.app.has_consent("one", "api", "b.example"));
        assert!(f.app.has_consent("one", "fixed", "a.example"));
        assert!(!f.reopen().has_consent("one", "api", "a.example"), "revocation is saved");
        f.app.revoke("one", "api", "never-granted.example").unwrap();
    }
}
