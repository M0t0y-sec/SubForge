use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::error::ProviderError;

const DEFAULT_SERVICE: &str = "SubForge";

/// Abstraction for secure API key storage (OS keyring or encrypted local fallback).
pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), ProviderError>;
    fn get_secret(&self, key: &str) -> Result<Option<String>, ProviderError>;
    fn delete_secret(&self, key: &str) -> Result<(), ProviderError>;
}

/// OS Credential Manager / Keychain store backed by `keyring`.
#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service: String,
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new(DEFAULT_SERVICE)
    }
}

impl KeyringSecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }
}

impl SecretStore for KeyringSecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), ProviderError> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| ProviderError::SecretStore(e.to_string()))?;
        entry
            .set_password(value)
            .map_err(|e| ProviderError::SecretStore(e.to_string()))
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, ProviderError> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| ProviderError::SecretStore(e.to_string()))?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(ProviderError::SecretStore(e.to_string())),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<(), ProviderError> {
        let entry = keyring::Entry::new(&self.service, key)
            .map_err(|e| ProviderError::SecretStore(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(ProviderError::SecretStore(e.to_string())),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedBlob {
    nonce_b64: String,
    ciphertext_b64: String,
    tag_b64: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct EncryptedVaultFile {
    version: u32,
    entries: HashMap<String, EncryptedBlob>,
}

/// Encrypted local file fallback secret store for headless environments or CI tests.
/// Uses SHA-256 CTR stream encryption with keyed SHA-256 authentication tag.
#[derive(Debug)]
pub struct EncryptedFileSecretStore {
    path: PathBuf,
    master_key: [u8; 32],
    lock: Mutex<()>,
}

impl EncryptedFileSecretStore {
    pub fn new(path: impl AsRef<Path>, passphrase: &str) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(b"subforge-vault-v1:");
        hasher.update(passphrase.as_bytes());
        let digest = hasher.finalize();
        let mut master_key = [0u8; 32];
        master_key.copy_from_slice(&digest);
        Self {
            path: path.as_ref().to_path_buf(),
            master_key,
            lock: Mutex::new(()),
        }
    }

    fn derive_keystream(&self, nonce: &[u8; 16], len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        let mut counter: u32 = 0;
        while out.len() < len {
            let mut hasher = Sha256::new();
            hasher.update(self.master_key);
            hasher.update(nonce);
            hasher.update(counter.to_le_bytes());
            let block = hasher.finalize();
            let remaining = len - out.len();
            out.extend_from_slice(&block[..remaining.min(block.len())]);
            counter = counter.wrapping_add(1);
        }
        out
    }

    fn compute_tag(&self, key_name: &str, nonce: &[u8; 16], ciphertext: &[u8]) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(b"subforge-mac-v1:");
        hasher.update(self.master_key);
        hasher.update(key_name.as_bytes());
        hasher.update(nonce);
        hasher.update(ciphertext);
        let digest = hasher.finalize();
        let mut tag = [0u8; 32];
        tag.copy_from_slice(&digest);
        tag
    }

    fn encrypt(&self, key_name: &str, plaintext: &str) -> EncryptedBlob {
        let mut nonce = [0u8; 16];
        rand::thread_rng().fill_bytes(&mut nonce);
        let plain = plaintext.as_bytes();
        let stream = self.derive_keystream(&nonce, plain.len());
        let ciphertext: Vec<u8> = plain
            .iter()
            .zip(stream.iter())
            .map(|(p, k)| p ^ k)
            .collect();
        let tag = self.compute_tag(key_name, &nonce, &ciphertext);
        EncryptedBlob {
            nonce_b64: B64.encode(nonce),
            ciphertext_b64: B64.encode(&ciphertext),
            tag_b64: B64.encode(tag),
        }
    }

    fn decrypt(&self, key_name: &str, blob: &EncryptedBlob) -> Result<String, ProviderError> {
        let nonce_vec = B64
            .decode(&blob.nonce_b64)
            .map_err(|e| ProviderError::SecretStore(format!("invalid nonce: {e}")))?;
        if nonce_vec.len() != 16 {
            return Err(ProviderError::SecretStore("invalid nonce length".into()));
        }
        let mut nonce = [0u8; 16];
        nonce.copy_from_slice(&nonce_vec);

        let ciphertext = B64
            .decode(&blob.ciphertext_b64)
            .map_err(|e| ProviderError::SecretStore(format!("invalid ciphertext: {e}")))?;
        let tag_vec = B64
            .decode(&blob.tag_b64)
            .map_err(|e| ProviderError::SecretStore(format!("invalid tag: {e}")))?;

        let expected = self.compute_tag(key_name, &nonce, &ciphertext);
        if tag_vec.as_slice() != expected.as_slice() {
            return Err(ProviderError::SecretStore(
                "secret integrity check failed".into(),
            ));
        }

        let stream = self.derive_keystream(&nonce, ciphertext.len());
        let plain: Vec<u8> = ciphertext
            .iter()
            .zip(stream.iter())
            .map(|(c, k)| c ^ k)
            .collect();
        String::from_utf8(plain)
            .map_err(|e| ProviderError::SecretStore(format!("invalid utf8 secret: {e}")))
    }

    fn load_vault(&self) -> Result<EncryptedVaultFile, ProviderError> {
        if !self.path.exists() {
            return Ok(EncryptedVaultFile {
                version: 1,
                entries: HashMap::new(),
            });
        }
        let data = fs::read_to_string(&self.path)
            .map_err(|e| ProviderError::SecretStore(format!("failed to read vault: {e}")))?;
        serde_json::from_str(&data)
            .map_err(|e| ProviderError::SecretStore(format!("corrupt vault file: {e}")))
    }

    fn save_vault(&self, vault: &EncryptedVaultFile) -> Result<(), ProviderError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| ProviderError::SecretStore(format!("failed to create dir: {e}")))?;
        }
        let tmp_path = self.path.with_extension("tmp");
        let json = serde_json::to_string_pretty(vault)
            .map_err(|e| ProviderError::SecretStore(format!("failed to serialize vault: {e}")))?;
        fs::write(&tmp_path, json)
            .map_err(|e| ProviderError::SecretStore(format!("failed to write temp vault: {e}")))?;
        fs::rename(&tmp_path, &self.path)
            .map_err(|e| ProviderError::SecretStore(format!("failed to finalize vault: {e}")))?;
        Ok(())
    }
}

impl SecretStore for EncryptedFileSecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), ProviderError> {
        let _guard = self.lock.lock().expect("vault lock poisoned");
        let mut vault = self.load_vault()?;
        vault.version = 1;
        vault.entries.insert(key.to_string(), self.encrypt(key, value));
        self.save_vault(&vault)
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, ProviderError> {
        let _guard = self.lock.lock().expect("vault lock poisoned");
        let vault = self.load_vault()?;
        match vault.entries.get(key) {
            Some(blob) => Ok(Some(self.decrypt(key, blob)?)),
            None => Ok(None),
        }
    }

    fn delete_secret(&self, key: &str) -> Result<(), ProviderError> {
        let _guard = self.lock.lock().expect("vault lock poisoned");
        let mut vault = self.load_vault()?;
        vault.entries.remove(key);
        self.save_vault(&vault)
    }
}

/// Composite secret store: prefers OS Credential Manager / Keychain and transparently falls back
/// to an encrypted local vault when the OS keyring is unavailable (e.g., headless CI).
#[derive(Debug)]
pub struct CompositeSecretStore {
    keyring: KeyringSecretStore,
    fallback: EncryptedFileSecretStore,
}

impl CompositeSecretStore {
    pub fn new(service: impl Into<String>, fallback_path: impl AsRef<Path>, passphrase: &str) -> Self {
        Self {
            keyring: KeyringSecretStore::new(service),
            fallback: EncryptedFileSecretStore::new(fallback_path, passphrase),
        }
    }
}

impl SecretStore for CompositeSecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), ProviderError> {
        match self.keyring.set_secret(key, value) {
            Ok(()) => Ok(()),
            Err(err) => {
                tracing::warn!(error = %err, "OS keyring unavailable; falling back to encrypted local vault");
                self.fallback.set_secret(key, value)
            }
        }
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, ProviderError> {
        match self.keyring.get_secret(key) {
            Ok(Some(v)) => Ok(Some(v)),
            Ok(None) => self.fallback.get_secret(key),
            Err(err) => {
                tracing::warn!(error = %err, "OS keyring read failed; checking encrypted local vault");
                self.fallback.get_secret(key)
            }
        }
    }

    fn delete_secret(&self, key: &str) -> Result<(), ProviderError> {
        let _ = self.keyring.delete_secret(key);
        self.fallback.delete_secret(key)
    }
}

/// In-memory secret store for tests and ephemeral sessions.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: Mutex<HashMap<String, String>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn set_secret(&self, key: &str, value: &str) -> Result<(), ProviderError> {
        self.entries
            .lock()
            .expect("in-memory secret store poisoned")
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> Result<Option<String>, ProviderError> {
        Ok(self
            .entries
            .lock()
            .expect("in-memory secret store poisoned")
            .get(key)
            .cloned())
    }

    fn delete_secret(&self, key: &str) -> Result<(), ProviderError> {
        self.entries
            .lock()
            .expect("in-memory secret store poisoned")
            .remove(key);
        Ok(())
    }
}
