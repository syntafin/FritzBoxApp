pub mod app_monitor;
pub mod history;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use app_monitor::{
    normalize_exe_key, AppChangeEvent, AppFingerprint, AppFingerprintInput, AppUsageBucketPoint,
    AppUsageEntry, AppUsageResponse,
};
pub use history::{
    DevicePresence, DslHistoryPoint, HistoryPoint, HistoryRange, HistoryResponse, HostSnapshot,
    SmartHomeHistoryPoint, SmartHomeSampleInput, ThroughputStore, VolumeHistoryResponse,
    VolumePoint,
};

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("Filesystem error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("Database error: {0}")]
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

/// Recurring FRITZ!Box reboot settings for the desktop app.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterRestartSchedule {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_router_restart_interval_hours")]
    pub interval_hours: u64,
    #[serde(default)]
    pub next_restart_at_unix: Option<i64>,
    #[serde(default)]
    pub last_attempt_at_unix: Option<i64>,
    #[serde(default)]
    pub last_success_at_unix: Option<i64>,
    #[serde(default)]
    pub last_error: Option<String>,
}

fn default_router_restart_interval_hours() -> u64 {
    168
}

impl Default for RouterRestartSchedule {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_hours: default_router_restart_interval_hours(),
            next_restart_at_unix: None,
            last_attempt_at_unix: None,
            last_success_at_unix: None,
            last_error: None,
        }
    }
}

/// Non-sensitive connection & app settings stored on disk (password lives in OS keyring).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionSettings {
    pub host: String,
    pub username: String,
    #[serde(default = "default_true")]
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
    #[serde(default)]
    pub router_restart_schedule: RouterRestartSchedule,
    #[serde(default)]
    pub start_as_admin: bool,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            host: "fritz.box".into(),
            username: String::new(),
            use_https: true,
            accept_invalid_certs: true,
            minimize_to_tray: true,
            desktop_notifications: true,
            collector_url: String::new(),
            collector_token: String::new(),
            server_proxy_live: true,
            dialer_mode: default_dialer_mode(),
            dialer_scheme: default_dialer_scheme(),
            dialer_exe_path: String::new(),
            router_restart_schedule: RouterRestartSchedule::default(),
            start_as_admin: false,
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
