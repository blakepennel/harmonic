//! Encrypted storage (SPEC §6).
//!
//! A random 256-bit data key lives in the OS keystore (Windows Credential Manager, which DPAPI
//! protects; macOS Keychain; Linux Secret Service). Each file is sealed with AES-256-GCM under
//! that key. If the keystore is unavailable, every operation fails. We never fall back to plaintext.

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, Generate, Key, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value};

const MAGIC: &[u8; 4] = b"HMS1";
const NONCE_LEN: usize = 12;
const KEYRING_SERVICE: &str = "Harmonic";
const KEYRING_USER: &str = "store-key-v1";

pub struct Vault {
    cipher: Aes256Gcm,
}

impl Vault {
    /// Loads the data key from the OS keystore, creating it on first use.
    pub fn open() -> Result<Self> {
        let entry =
            keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER).map_err(|e| anyhow!("OS keystore unavailable: {e}"))?;
        let key = match entry.get_secret() {
            Ok(k) if k.len() == 32 => k,
            Ok(_) => bail!("data key in the OS keystore is malformed"),
            Err(keyring::Error::NoEntry) => {
                let k = Key::<Aes256Gcm>::generate();
                entry
                    .set_secret(k.as_slice())
                    .map_err(|e| anyhow!("couldn't save data key to the OS keystore: {e}"))?;
                k.to_vec()
            }
            Err(e) => bail!("OS keystore unavailable: {e}"),
        };
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| anyhow!("bad key length"))?;
        Ok(Self { cipher })
    }

    /// A vault with a fresh random key that is never saved, so tests don't touch the OS keystore.
    #[cfg(test)]
    pub fn ephemeral() -> Self {
        Self { cipher: Aes256Gcm::new(&Key::<Aes256Gcm>::generate()) }
    }

    pub fn seal(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let nonce = Nonce::generate();
        let ct = self.cipher.encrypt(&nonce, plaintext).map_err(|_| anyhow!("encryption failed"))?;
        Ok([MAGIC.as_slice(), nonce.as_slice(), &ct].concat())
    }

    pub fn unseal(&self, blob: &[u8]) -> Result<Vec<u8>> {
        if blob.len() < MAGIC.len() + NONCE_LEN || &blob[..4] != MAGIC {
            bail!("not a Harmonic encrypted file");
        }
        let nonce = Nonce::try_from(&blob[4..4 + NONCE_LEN]).map_err(|_| anyhow!("bad nonce"))?;
        self.cipher
            .decrypt(&nonce, &blob[4 + NONCE_LEN..])
            .map_err(|_| anyhow!("decryption failed (tampered file or different key)"))
    }
}

/// A JSON object persisted as one encrypted file.
pub struct SealedMap {
    path: PathBuf,
}

impl SealedMap {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn load(&self, vault: &Vault) -> Result<Map<String, Value>> {
        match std::fs::read(&self.path) {
            Ok(blob) => {
                let plain = vault.unseal(&blob).with_context(|| format!("reading {}", self.path.display()))?;
                Ok(serde_json::from_slice(&plain)?)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, vault: &Vault, map: &Map<String, Value>) -> Result<()> {
        write_atomic(&self.path, &vault.seal(&serde_json::to_vec(map)?)?)
    }

    pub fn clear(&self) -> Result<()> {
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn seal_roundtrip_and_tamper() {
        let v = Vault::ephemeral();
        let blob = v.seal("héllo 你好".as_bytes()).unwrap();
        assert_eq!(v.unseal(&blob).unwrap(), "héllo 你好".as_bytes());
        assert!(!blob.windows(6).any(|w| w == "héllo".as_bytes()), "plaintext must not appear in the file");
        let mut bad = blob.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(v.unseal(&bad).is_err());
        assert!(Vault::ephemeral().unseal(&blob).is_err(), "another key must not open it");
    }

    #[test]
    fn sealed_files_have_the_documented_layout() {
        let v = Vault::ephemeral();
        let blob = v.seal(b"abc").unwrap();
        assert_eq!(&blob[..4], MAGIC);
        // magic + nonce + ciphertext + 16-byte GCM tag
        assert_eq!(blob.len(), 4 + NONCE_LEN + 3 + 16);
    }

    #[test]
    fn every_seal_uses_a_fresh_nonce() {
        let v = Vault::ephemeral();
        let a = v.seal(b"same").unwrap();
        let b = v.seal(b"same").unwrap();
        assert_ne!(a, b);
        assert_ne!(&a[4..4 + NONCE_LEN], &b[4..4 + NONCE_LEN]);
    }

    #[test]
    fn empty_plaintext_roundtrips() {
        let v = Vault::ephemeral();
        assert_eq!(v.unseal(&v.seal(b"").unwrap()).unwrap(), b"");
    }

    #[test]
    fn rejects_blobs_that_are_not_ours() {
        let v = Vault::ephemeral();
        assert!(v.unseal(b"").is_err());
        assert!(v.unseal(b"HMS1short").is_err());
        let mut wrong_magic = v.seal(b"x").unwrap();
        wrong_magic[0] = b'X';
        assert!(v.unseal(&wrong_magic).is_err());
        let mut bad_nonce = v.seal(b"x").unwrap();
        bad_nonce[5] ^= 1;
        assert!(v.unseal(&bad_nonce).is_err(), "the nonce is authenticated too");
    }

    #[test]
    fn sealed_map_roundtrips_and_is_not_plaintext() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::ephemeral();
        let file = SealedMap::new(dir.path().join("nested/store.bin"));
        assert!(file.load(&v).unwrap().is_empty(), "a missing file is an empty map");

        let map: Map<String, Value> =
            serde_json::from_value(json!({ "t:key": { "text": "secret words" }, "n": 3 })).unwrap();
        file.save(&v, &map).unwrap();
        assert_eq!(file.load(&v).unwrap(), map);

        let raw = std::fs::read(dir.path().join("nested/store.bin")).unwrap();
        assert!(!raw.windows(12).any(|w| w == b"secret words"));
        assert!(!dir.path().join("nested/store.tmp").exists(), "no temp file left behind");
    }

    #[test]
    fn sealed_map_fails_closed_on_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store.bin");
        let v = Vault::ephemeral();
        std::fs::write(&path, b"{\"plain\": \"json\"}").unwrap();
        assert!(SealedMap::new(&path).load(&v).is_err(), "plaintext is never accepted");
        SealedMap::new(&path).save(&v, &Map::new()).unwrap();
        assert!(SealedMap::new(&path).load(&Vault::ephemeral()).is_err(), "wrong key");
    }

    #[test]
    fn sealed_map_clear_is_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::ephemeral();
        let file = SealedMap::new(dir.path().join("store.bin"));
        file.clear().unwrap();
        file.save(&v, &Map::new()).unwrap();
        file.clear().unwrap();
        assert!(!dir.path().join("store.bin").exists());
        file.clear().unwrap();
    }

    #[test]
    fn write_atomic_creates_folders_and_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/c.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert!(!path.with_extension("tmp").exists());
    }
}
