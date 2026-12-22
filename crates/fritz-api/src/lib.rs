pub mod aha;
pub mod callmonitor;
pub mod digest;
pub mod error;
pub mod hosts;
pub mod internet;
mod response;
pub mod system;
pub mod telephony;
pub mod tr064;
pub mod wlan;

use serde::{Deserialize, Serialize};

pub use aha::{DnsFilterSnapshot, SmartHomeDevice};
pub use callmonitor::{CallMonitorEvent, CallMonitorEventKind};
pub use error::{FritzError, Result};
pub use hosts::NetworkHost;
pub use internet::{DslLineInfo, InternetStatus, ThroughputSample};
pub use system::{DeviceLogEntry, SystemStatus, UpdateInfo};
pub use telephony::{CallEntry, PhonebookContact, TamInfo, TamMessage};
pub use wlan::WlanNetworkInfo;

/// Connection settings for a FRITZ!Box instance.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FritzConfig {
    /// Hostname or IP address, e.g. `fritz.box` or `192.168.178.1`.
    pub host: String,
    /// FRITZ!Box user name (may be empty on older setups without user accounts).
    pub username: String,
    /// FRITZ!Box password (never persisted in plain config files).
    pub password: String,
    /// Whether to use HTTPS (port 443 for AHA, port 49443 for TR-064).
    pub use_https: bool,
    /// Allow self-signed TLS certificates (typical for local FRITZ!Box HTTPS).
    pub accept_invalid_certs: bool,
}

impl FritzConfig {
    pub fn normalized_host(&self) -> String {
        self.host
            .trim()
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string()
    }

    pub fn aha_base_url(&self) -> String {
        let scheme = if self.use_https { "https" } else { "http" };
        format!("{scheme}://{}", self.normalized_host())
    }

    pub fn tr064_base_url(&self) -> String {
        if self.use_https {
            format!("https://{}:49443", self.normalized_host())
        } else {
            format!("http://{}:49000", self.normalized_host())
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub model_name: String,
    pub software_version: String,
    pub serial_number: Option<String>,
    pub uptime_seconds: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tr064TestResult {
    pub ok: bool,
    pub device_info: Option<DeviceInfo>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AhaTestResult {
    pub ok: bool,
    pub auth_mode: Option<String>,
    pub device_count: Option<usize>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionTestReport {
    pub tr064: Tr064TestResult,
    pub aha: AhaTestResult,
}

/// Runs both TR-064 (DeviceInfo:GetInfo) and AHA (login_sid.lua + device list) checks.
pub async fn test_connection(config: &FritzConfig) -> ConnectionTestReport {
    let tr064_fut = async {
        match tr064::Tr064Client::new(config.clone()) {
            Ok(client) => match client.get_device_info().await {
                Ok(info) => Tr064TestResult {
                    ok: true,
                    device_info: Some(info),
                    error: None,
                },
                Err(err) => Tr064TestResult {
                    ok: false,
                    device_info: None,
                    error: Some(err.to_string()),
                },
            },
            Err(err) => Tr064TestResult {
                ok: false,
                device_info: None,
                error: Some(err.to_string()),
            },
        }
    };

    let aha_fut = async {
        match aha::AhaClient::new(config.clone()) {
            Ok(client) => match client.test_login_and_list().await {
                Ok((auth_mode, device_count)) => AhaTestResult {
                    ok: true,
                    auth_mode: Some(auth_mode),
                    device_count: Some(device_count),
                    error: None,
                },
                Err(err) => AhaTestResult {
                    ok: false,
                    auth_mode: None,
                    device_count: None,
                    error: Some(err.to_string()),
                },
            },
            Err(err) => AhaTestResult {
                ok: false,
                auth_mode: None,
                device_count: None,
                error: Some(err.to_string()),
            },
        }
    };

    let (tr064, aha) = tokio::join!(tr064_fut, aha_fut);
    ConnectionTestReport { tr064, aha }
}
