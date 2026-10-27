//! Encrypted storage (SPEC §6).
//!
//! A random 256-bit data key lives in the OS keystore (Windows Credential Manager, which DPAPI
//! protects; macOS Keychain; Linux Secret Service). Each file is sealed with AES-256-GCM under
//! that key. If the keystore is unavailable, every operation fails. We never fall back to plaintext.

use std::path::{Path, PathBuf};

use aes_gcm::aead::{Aead, Generate, Key, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, Context, Result};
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
        let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)
            .map_err(|e| anyhow!("OS keystore unavailable: {e}"))?;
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

    #[test]
    fn seal_roundtrip_and_tamper() {
        let v = Vault { cipher: Aes256Gcm::new(&Key::<Aes256Gcm>::generate()) };
        let blob = v.seal("héllo 你好".as_bytes()).unwrap();
        assert_eq!(v.unseal(&blob).unwrap(), "héllo 你好".as_bytes());
        assert!(!blob.windows(5).any(|w| w == b"h\xc3\xa9llo"));
        let mut bad = blob.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(v.unseal(&bad).is_err());
        let other = Vault { cipher: Aes256Gcm::new(&Key::<Aes256Gcm>::generate()) };
        assert!(other.unseal(&blob).is_err());
    }
}
