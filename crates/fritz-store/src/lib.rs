pub mod history;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use history::{
    DevicePresence, DslHistoryPoint, HistoryPoint, HistoryRange, HistoryResponse, HostSnapshot,
    SmartHomeHistoryPoint, SmartHomeSampleInput, ThroughputStore, VolumeHistoryResponse,
    VolumePoint,
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("Dateisystem-Fehler: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON-Fehler: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Datenbank-Fehler: {0}")]
    Sqlite(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, StoreError>;

fn default_true() -> bool {
    true
}

fn default_dialer_mode() -> String {
    "uri".into()
}

fn default_dialer_scheme() -> String {
    "tel".into()
}

/// Non-sensitive connection & app settings stored on disk (password lives in OS keyring).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSettings {
    pub host: String,
    pub username: String,
    pub use_https: bool,
    pub accept_invalid_certs: bool,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default = "default_true")]
    pub desktop_notifications: bool,
    #[serde(default)]
    pub collector_url: String,
    #[serde(default)]
    pub collector_token: String,
    #[serde(default = "default_true")]
    pub server_proxy_live: bool,
    #[serde(default = "default_dialer_mode")]
    pub dialer_mode: String,
    #[serde(default = "default_dialer_scheme")]
    pub dialer_scheme: String,
    #[serde(default)]
    pub dialer_exe_path: String,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            host: "fritz.box".into(),
            username: String::new(),
            use_https: false,
            accept_invalid_certs: true,
            minimize_to_tray: true,
            desktop_notifications: true,
            collector_url: String::new(),
            collector_token: String::new(),
            server_proxy_live: true,
            dialer_mode: default_dialer_mode(),
            dialer_scheme: default_dialer_scheme(),
            dialer_exe_path: String::new(),
        }
    }
}

pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(app_data_dir: &Path) -> Self {
        Self {
            path: app_data_dir.join("settings.json"),
        }
    }

    pub fn load(&self) -> Result<ConnectionSettings> {
        if !self.path.exists() {
            return Ok(ConnectionSettings::default());
        }
        let raw = fs::read_to_string(&self.path)?;
        let settings = serde_json::from_str(&raw)?;
        Ok(settings)
    }

    pub fn save(&self, settings: &ConnectionSettings) -> Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(settings)?;
        fs::write(&self.path, json)?;
        Ok(())
    }
}
