use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{Error, Result};

/// Persistent PTP/IP client identity (GUID + friendly name).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Identity {
    /// 16 raw bytes, stored as hex for readability.
    pub guid_hex: String,
    pub client_name: String,
}

impl Identity {
    pub fn guid_bytes(&self) -> Result<[u8; 16]> {
        let bytes = hex::decode(self.guid_hex.trim())
            .map_err(|e| Error::Identity(format!("invalid guid_hex: {e}")))?;
        if bytes.len() != 16 {
            return Err(Error::Identity(format!(
                "guid must be 16 bytes, got {}",
                bytes.len()
            )));
        }
        let mut out = [0u8; 16];
        out.copy_from_slice(&bytes);
        Ok(out)
    }

    pub fn new_random(client_name: impl Into<String>) -> Self {
        let guid = Uuid::new_v4();
        Self {
            guid_hex: hex::encode(guid.as_bytes()),
            client_name: client_name.into(),
        }
    }
}

pub fn identity_dir() -> Result<PathBuf> {
    let base = dirs::config_dir().ok_or_else(|| {
        Error::Identity("could not resolve config directory".into())
    })?;
    Ok(base.join("dubDSLR"))
}

pub fn identity_path() -> Result<PathBuf> {
    Ok(identity_dir()?.join("identity.toml"))
}

pub fn load_or_create(default_name: &str) -> Result<Identity> {
    let path = identity_path()?;
    if path.exists() {
        let text = fs::read_to_string(&path)?;
        let id: Identity = toml::from_str(&text)
            .map_err(|e| Error::Identity(format!("parse identity.toml: {e}")))?;
        let _ = id.guid_bytes()?;
        tracing::info!(path = %path.display(), name = %id.client_name, "loaded identity");
        return Ok(id);
    }
    let id = Identity::new_random(default_name);
    save(&id)?;
    tracing::info!(
        path = %path.display(),
        guid = %id.guid_hex,
        name = %id.client_name,
        "created new identity"
    );
    Ok(id)
}

pub fn save(id: &Identity) -> Result<()> {
    let dir = identity_dir()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("identity.toml");
    let text = toml::to_string_pretty(id)
        .map_err(|e| Error::Identity(format!("serialize identity: {e}")))?;
    fs::write(&path, text)?;
    Ok(())
}
