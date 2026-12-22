mod app_monitor;
mod secrets;

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use app_monitor::{AppMonitorSnapshot, AppMonitorState, MonitorPoller};
use base64::Engine as _;
use fritz_api::aha::AhaClient;
use fritz_api::callmonitor::parse_callmonitor_line;
use fritz_api::tr064::Tr064Client;
use fritz_api::{
    CallEntry, ConnectionTestReport, DeviceLogEntry, DnsFilterSnapshot, DslLineInfo, FritzConfig,
    FritzError, InternetStatus, NetworkHost, PhonebookContact, SmartHomeDevice, SystemStatus,
    TamInfo, TamMessage, ThroughputSample, WlanNetworkInfo,
};
use fritz_store::{
    AppChangeEvent, AppFingerprint, AppUsageResponse, DevicePresence, DslHistoryPoint,
    HistoryRange, HistoryResponse, HostSnapshot, RouterRestartSchedule, SettingsStore,
    SmartHomeHistoryPoint, SmartHomeSampleInput, ThroughputStore, VolumeHistoryResponse,
};
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_notification::NotificationExt;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallMonitorStatus {
    pub connected: bool,
    pub host: String,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TamOverview {
    pub tams: Vec<TamInfo>,
    pub messages: Vec<TamMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WlanNetworkView {
    pub info: WlanNetworkInfo,
    pub qr_svg: Option<String>,
}

struct AppState {
    throughput_store: Arc<ThroughputStore>,
    aha_sid: Mutex<Option<String>>,
    callmonitor_status: Arc<Mutex<CallMonitorStatus>>,
    app_monitor: Arc<AppMonitorState>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSettings {
    pub host: String,
    pub username: String,
    pub use_https: bool,
    pub accept_invalid_certs: bool,
    pub minimize_to_tray: bool,
    pub desktop_notifications: bool,
    pub collector_url: String,
    pub collector_token: String,
    pub server_proxy_live: bool,
    pub dialer_mode: String,
    pub dialer_scheme: String,
    pub dialer_exe_path: String,
    pub start_as_admin: bool,
    pub has_stored_password: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPayload {
    pub host: String,
    pub username: String,
    pub password: String,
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
    pub start_as_admin: bool,
}

fn default_true() -> bool {
    true
}

fn default_dialer_mode() -> String {
    "uri".into()
}

fn default_dialer_scheme() -> String {
    "tel".into()
}

fn settings_store(app: &AppHandle) -> Result<SettingsStore, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("App data directory unavailable: {e}"))?;
    Ok(SettingsStore::new(&dir))
}

fn build_saved_config(app: &AppHandle) -> Result<FritzConfig, String> {
    let store = settings_store(app)?;
    let settings = store
        .load()
        .map_err(|e| format!("Could not load settings: {e}"))?;
    let password = secrets::load_password()?.unwrap_or_default();

    Ok(FritzConfig {
        host: settings.host,
        username: settings.username,
        password,
        use_https: settings.use_https,
        accept_invalid_certs: settings.accept_invalid_certs,
    })
}

#[tauri::command]
fn load_connection_settings(app: AppHandle) -> Result<LoadedSettings, String> {
    let store = settings_store(&app)?;
    let settings = store
        .load()
        .map_err(|e| format!("Could not load settings: {e}"))?;
    let has_stored_password = secrets::load_password()?.is_some();

    Ok(LoadedSettings {
        host: settings.host,
        username: settings.username,
        use_https: settings.use_https,
        accept_invalid_certs: settings.accept_invalid_certs,
        minimize_to_tray: settings.minimize_to_tray,
        desktop_notifications: settings.desktop_notifications,
        collector_url: settings.collector_url,
        collector_token: settings.collector_token,
        server_proxy_live: settings.server_proxy_live,
        dialer_mode: settings.dialer_mode,
        dialer_scheme: settings.dialer_scheme,
        dialer_exe_path: settings.dialer_exe_path,
        start_as_admin: settings.start_as_admin,
        has_stored_password,
    })
}

#[tauri::command]
fn save_connection_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    payload: SettingsPayload,
) -> Result<LoadedSettings, String> {
    let store = settings_store(&app)?;
    let dialer_mode = match payload.dialer_mode.trim() {
        "executable" => "executable".to_string(),
        _ => "uri".to_string(),
    };
    let dialer_scheme = match payload.dialer_scheme.trim() {
        "sip" => "sip".to_string(),
        "callto" => "callto".to_string(),
        _ => "tel".to_string(),
    };
    let mut settings = store
        .load()
        .map_err(|e| format!("Could not load settings: {e}"))?;
    settings.host = payload.host.trim().to_string();
    settings.username = payload.username.trim().to_string();
    settings.use_https = payload.use_https;
    settings.accept_invalid_certs = payload.accept_invalid_certs;
    settings.minimize_to_tray = payload.minimize_to_tray;
    settings.desktop_notifications = payload.desktop_notifications;
    settings.collector_url = payload
        .collector_url
        .trim()
        .trim_end_matches('/')
        .to_string();
    settings.collector_token = payload.collector_token.trim().to_string();
    settings.server_proxy_live = payload.server_proxy_live;
    settings.dialer_mode = dialer_mode;
    settings.dialer_scheme = dialer_scheme;
    settings.dialer_exe_path = payload.dialer_exe_path.trim().to_string();
    settings.start_as_admin = payload.start_as_admin;

    store
        .save(&settings)
        .map_err(|e| format!("Could not save settings: {e}"))?;

    if !payload.password.is_empty() {
        secrets::save_password(&payload.password)?;
    }

    if let Ok(mut guard) = state.aha_sid.lock() {
        *guard = None;
    }

    let has_stored_password = secrets::load_password()?.is_some();

    Ok(LoadedSettings {
        host: settings.host,
        username: settings.username,
        use_https: settings.use_https,
        accept_invalid_certs: settings.accept_invalid_certs,
        minimize_to_tray: settings.minimize_to_tray,
        desktop_notifications: settings.desktop_notifications,
        collector_url: settings.collector_url,
        collector_token: settings.collector_token,
        server_proxy_live: settings.server_proxy_live,
        dialer_mode: settings.dialer_mode,
        dialer_scheme: settings.dialer_scheme,
        dialer_exe_path: settings.dialer_exe_path,
        start_as_admin: settings.start_as_admin,
        has_stored_password,
    })
}

#[tauri::command]
fn clear_stored_password(state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(mut guard) = state.aha_sid.lock() {
        *guard = None;
    }
    secrets::delete_password()
}

#[tauri::command]
async fn test_fritz_connection(payload: SettingsPayload) -> Result<ConnectionTestReport, String> {
    let password = if payload.password.is_empty() {
        secrets::load_password()?.unwrap_or_default()
    } else {
        payload.password
    };

    let config = FritzConfig {
        host: payload.host,
        username: payload.username,
        password,
        use_https: payload.use_https,
        accept_invalid_certs: payload.accept_invalid_certs,
    };

    Ok(fritz_api::test_connection(&config).await)
}

#[tauri::command]
async fn get_internet_status(app: AppHandle) -> Result<InternetStatus, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .get_internet_status()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_throughput_sample(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ThroughputSample, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        return collector_get_json::<ThroughputSample>(&base, &token, "/api/throughput/latest")
            .await;
    }

    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    let sample = client
        .get_throughput_sample()
        .await
        .map_err(|e| e.to_string())?;

    let ts_sec = (sample.timestamp_ms / 1000) as i64;
    let _ = state.throughput_store.record_sample(
        ts_sec,
        sample.downstream_bytes_per_sec,
        sample.upstream_bytes_per_sec,
    );
    if let (Some(rx), Some(tx)) = (sample.total_bytes_received, sample.total_bytes_sent) {
        let _ = state
            .throughput_store
            .record_volume_counters(ts_sec, rx, tx);
    }

    Ok(sample)
}

fn range_query_str(range: HistoryRange) -> &'static str {
    match range {
        HistoryRange::Day => "day",
        HistoryRange::Week => "week",
        HistoryRange::Month => "month",
        HistoryRange::ThreeMonths => "threeMonths",
        HistoryRange::Year => "year",
    }
}

fn load_collector_config(app: &AppHandle) -> Option<(String, String)> {
    let settings = settings_store(app).ok()?.load().ok()?;
    let url = settings
        .collector_url
        .trim()
        .trim_end_matches('/')
        .to_string();
    if url.is_empty() {
        None
    } else {
        Some((url, settings.collector_token.trim().to_string()))
    }
}

fn load_live_proxy_config(app: &AppHandle) -> Option<(String, String)> {
    let settings = settings_store(app).ok()?.load().ok()?;
    if !settings.server_proxy_live {
        return None;
    }
    let url = settings
        .collector_url
        .trim()
        .trim_end_matches('/')
        .to_string();
    if url.is_empty() {
        None
    } else {
        Some((url, settings.collector_token.trim().to_string()))
    }
}

async fn collector_get_json<T: serde::de::DeserializeOwned>(
    base_url: &str,
    token: &str,
    path_and_query: &str,
) -> Result<T, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let url = format!("{base_url}{path_and_query}");
    let mut req = client.get(&url);
    if !token.is_empty() {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("NAS server unreachable ({url}): {e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("Invalid response from NAS server: {e}"))?;
    if !status.is_success() {
        let detail = text.trim();
        return if detail.is_empty() {
            Err(format!("NAS-Server meldet HTTP {}", status.as_u16()))
        } else {
            Err(format!("NAS-Server (HTTP {}): {detail}", status.as_u16()))
        };
    }
    serde_json::from_str::<T>(&text).map_err(|e| format!("Could not read NAS server JSON: {e}"))
}

async fn collector_post_json<B: serde::Serialize, T: serde::de::DeserializeOwned>(
    base_url: &str,
    token: &str,
    path: &str,
    body: &B,
) -> Result<T, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let url = format!("{base_url}{path}");
    let body_json =
        serde_json::to_string(body).map_err(|e| format!("JSON serialization failed: {e}"))?;
    let mut req = client
        .post(&url)
        .header("Content-Type", "application/json")
        .body(body_json);
    if !token.is_empty() {
        req = req.header("Authorization", format!("Bearer {token}"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("NAS server unreachable ({url}): {e}"))?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| format!("Invalid response from NAS server: {e}"))?;
    if !status.is_success() {
        let detail = text.trim();
        return if detail.is_empty() {
            Err(format!("NAS-Server meldet HTTP {}", status.as_u16()))
        } else {
            Err(format!("NAS-Server (HTTP {}): {detail}", status.as_u16()))
        };
    }
    serde_json::from_str::<T>(&text).map_err(|e| format!("Could not read NAS server JSON: {e}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectorHealth {
    pub ok: bool,
    pub version: String,
    pub fritz_host: String,
}

#[tauri::command]
async fn test_collector_server(url: String, token: String) -> Result<CollectorHealth, String> {
    let base = url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Enter a server URL (for example, http://192.168.178.10:8787).".into());
    }
    collector_get_json::<CollectorHealth>(base, token.trim(), "/api/health").await
}

#[tauri::command]
async fn get_throughput_history(
    app: AppHandle,
    range: HistoryRange,
    state: State<'_, AppState>,
) -> Result<HistoryResponse, String> {
    if let Some((base, token)) = load_collector_config(&app) {
        let q = format!("/api/history/throughput?range={}", range_query_str(range));
        if let Ok(remote) = collector_get_json::<HistoryResponse>(&base, &token, &q).await {
            return Ok(remote);
        }
    }
    state
        .throughput_store
        .query_history(range)
        .map_err(|e| format!("Could not load throughput history: {e}"))
}

#[tauri::command]
async fn get_volume_history(
    app: AppHandle,
    range: HistoryRange,
    state: State<'_, AppState>,
) -> Result<VolumeHistoryResponse, String> {
    if let Some((base, token)) = load_collector_config(&app) {
        let q = format!("/api/history/volume?range={}", range_query_str(range));
        if let Ok(remote) = collector_get_json::<VolumeHistoryResponse>(&base, &token, &q).await {
            return Ok(remote);
        }
    }
    state
        .throughput_store
        .query_volume_history(range)
        .map_err(|e| format!("Could not load usage statistics: {e}"))
}

#[tauri::command]
async fn get_network_hosts(app: AppHandle) -> Result<Vec<NetworkHost>, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        return collector_get_json::<Vec<NetworkHost>>(&base, &token, "/api/hosts").await;
    }
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.get_network_hosts().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn wake_on_lan(app: AppHandle, mac_address: String) -> Result<(), String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .wake_on_lan(&mac_address)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_host_wan_access(
    app: AppHandle,
    ip_address: String,
    disallow: bool,
) -> Result<(), String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .set_host_wan_access(&ip_address, disallow)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_device_presence(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<DevicePresence>, String> {
    if let Some((base, token)) = load_collector_config(&app) {
        if let Ok(remote) =
            collector_get_json::<Vec<DevicePresence>>(&base, &token, "/api/history/presence").await
        {
            return Ok(remote);
        }
    }
    state
        .throughput_store
        .query_device_presence()
        .map_err(|e| format!("Could not load device presence: {e}"))
}

#[tauri::command]
async fn reconnect_internet(app: AppHandle) -> Result<(), String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.reconnect_internet().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn block_phone_number(app: AppHandle, number: String, label: String) -> Result<(), String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .block_phone_number(&number, &label)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_system_status(app: AppHandle) -> Result<SystemStatus, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.get_system_status().await.map_err(|e| e.to_string())
}

const MIN_ROUTER_RESTART_INTERVAL_HOURS: u64 = 1;
const MAX_ROUTER_RESTART_INTERVAL_HOURS: u64 = 8_760;

#[tauri::command]
fn get_router_restart_schedule(app: AppHandle) -> Result<RouterRestartSchedule, String> {
    settings_store(&app)?
        .load()
        .map(|settings| settings.router_restart_schedule)
        .map_err(|error| format!("Could not load restart schedule: {error}"))
}

#[tauri::command]
fn save_router_restart_schedule(
    app: AppHandle,
    enabled: bool,
    interval_hours: u64,
) -> Result<RouterRestartSchedule, String> {
    if !(MIN_ROUTER_RESTART_INTERVAL_HOURS..=MAX_ROUTER_RESTART_INTERVAL_HOURS)
        .contains(&interval_hours)
    {
        return Err(format!(
            "Choose an interval from {MIN_ROUTER_RESTART_INTERVAL_HOURS} to {MAX_ROUTER_RESTART_INTERVAL_HOURS} hours."
        ));
    }

    let store = settings_store(&app)?;
    let mut settings = store
        .load()
        .map_err(|error| format!("Could not load settings: {error}"))?;
    if enabled {
        let config = build_saved_config(&app)?;
        if config.username.trim().is_empty() || config.password.is_empty() {
            return Err(
                "Save the FRITZ!Box username and password before enabling automatic restarts."
                    .into(),
            );
        }
    }

    let now = unix_time_seconds();
    let schedule = &mut settings.router_restart_schedule;
    schedule.enabled = enabled;
    schedule.interval_hours = interval_hours;
    schedule.next_restart_at_unix = enabled.then_some(now + (interval_hours as i64 * 3_600));
    schedule.last_error = None;
    let updated_schedule = schedule.clone();
    store
        .save(&settings)
        .map_err(|error| format!("Could not save restart schedule: {error}"))?;

    Ok(updated_schedule)
}

fn unix_time_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

async fn load_dns_filter_snapshot(
    client: &AhaClient,
    sid: &str,
) -> fritz_api::Result<DnsFilterSnapshot> {
    let settings = client.get_dns_filter_with_sid(sid).await?;
    let domains = client.get_dns_filter_domains_with_sid(sid).await?;
    let domains = domains
        .as_array()
        .cloned()
        .ok_or_else(|| FritzError::Xml("FRITZ!Box returned an invalid DNS domain list.".into()))?;
    Ok(DnsFilterSnapshot { settings, domains })
}

#[tauri::command]
async fn get_dns_filter(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<DnsFilterSnapshot, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        return collector_get_json(&base, &token, "/api/dnsfilter").await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match load_dns_filter_snapshot(&client, &sid).await {
        Ok(snapshot) => Ok(snapshot),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            load_dns_filter_snapshot(&client, &new_sid)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn set_dns_filter_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        struct Body {
            enabled: bool,
        }
        return collector_post_json(&base, &token, "/api/dnsfilter/enabled", &Body { enabled })
            .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client.set_dns_filter_enabled_with_sid(&sid, enabled).await {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .set_dns_filter_enabled_with_sid(&new_sid, enabled)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn set_dns_filter_auto_update(
    app: AppHandle,
    state: State<'_, AppState>,
    enabled: bool,
    interval_seconds: u64,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body {
            enabled: bool,
            interval_seconds: u64,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/auto-update",
            &Body {
                enabled,
                interval_seconds,
            },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client
        .set_dns_filter_auto_update_with_sid(&sid, enabled, interval_seconds)
        .await
    {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .set_dns_filter_auto_update_with_sid(&new_sid, enabled, interval_seconds)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn upsert_dns_filter_domain(
    app: AppHandle,
    state: State<'_, AppState>,
    domain: String,
    action: String,
    comment: String,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            domain: &'a str,
            action: &'a str,
            comment: &'a str,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/domains",
            &Body {
                domain: &domain,
                action: &action,
                comment: &comment,
            },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client
        .upsert_dns_filter_domain_with_sid(&sid, &domain, &action, &comment)
        .await
    {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .upsert_dns_filter_domain_with_sid(&new_sid, &domain, &action, &comment)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn remove_dns_filter_domain(
    app: AppHandle,
    state: State<'_, AppState>,
    uid: String,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        struct Body<'a> {
            uid: &'a str,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/domains/remove",
            &Body { uid: &uid },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client.remove_dns_filter_domain_with_sid(&sid, &uid).await {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .remove_dns_filter_domain_with_sid(&new_sid, &uid)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn create_dns_filter_list(
    app: AppHandle,
    state: State<'_, AppState>,
    name: String,
    url: String,
) -> Result<String, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        struct Body<'a> {
            name: &'a str,
            url: &'a str,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/lists",
            &Body { name: &name, url: &url },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client.create_dns_filter_list_with_sid(&sid, &name, &url).await {
        Ok(uid) => Ok(uid),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .create_dns_filter_list_with_sid(&new_sid, &name, &url)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn update_dns_filter_list(
    app: AppHandle,
    state: State<'_, AppState>,
    uid: String,
    name: String,
    url: String,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        struct Body<'a> {
            uid: &'a str,
            name: &'a str,
            url: &'a str,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/lists/update",
            &Body { uid: &uid, name: &name, url: &url },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client.update_dns_filter_list_with_sid(&sid, &uid, &name, &url).await {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .update_dns_filter_list_with_sid(&new_sid, &uid, &name, &url)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn set_dns_filter_list_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    uid: String,
    enabled: bool,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        struct Body<'a> {
            uid: &'a str,
            enabled: bool,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/lists/enabled",
            &Body { uid: &uid, enabled },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client
        .set_dns_filter_list_enabled_with_sid(&sid, &uid, enabled)
        .await
    {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .set_dns_filter_list_enabled_with_sid(&new_sid, &uid, enabled)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

#[tauri::command]
async fn remove_dns_filter_list(
    app: AppHandle,
    state: State<'_, AppState>,
    uid: String,
) -> Result<(), String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        struct Body<'a> {
            uid: &'a str,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/dnsfilter/lists/remove",
            &Body { uid: &uid },
        )
        .await;
    }
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|error| error.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;
    match client.remove_dns_filter_list_with_sid(&sid, &uid).await {
        Ok(()) => Ok(()),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .remove_dns_filter_list_with_sid(&new_sid, &uid)
                .await
                .map_err(|error| error.to_string())
        }
        Err(error) => Err(error.to_string()),
    }
}

fn open_with_default_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut command = std::process::Command::new("rundll32");
    #[cfg(target_os = "windows")]
    command.args(["url.dll,FileProtocolHandler", url]);

    #[cfg(target_os = "macos")]
    let mut command = std::process::Command::new("open");
    #[cfg(target_os = "macos")]
    command.arg(url);

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let mut command = std::process::Command::new("xdg-open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    command.arg(url);

    command
        .spawn()
        .map_err(|error| format!("Could not open the FRITZ!Box page: {error}"))?;
    Ok(())
}

/// Opens the FRITZ!Box web interface in the system's default browser.
#[tauri::command]
fn open_router_page(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return Err(
            "The FRITZ!Box address must start with http:// or https://.".into(),
        );
    }
    open_with_default_browser(&trimmed)
}

async fn get_or_login_aha_sid(client: &AhaClient, state: &AppState) -> Result<String, String> {
    if let Ok(guard) = state.aha_sid.lock() {
        if let Some(sid) = guard.as_ref() {
            return Ok(sid.clone());
        }
    }
    let (sid, _) = client.login().await.map_err(|e| e.to_string())?;
    if let Ok(mut guard) = state.aha_sid.lock() {
        *guard = Some(sid.clone());
    }
    Ok(sid)
}

#[tauri::command]
async fn get_smart_home_devices(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<SmartHomeDevice>, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        return collector_get_json::<Vec<SmartHomeDevice>>(&base, &token, "/api/smarthome/devices")
            .await;
    }

    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|e| e.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;

    let devices = match client.get_devices_with_sid(&sid).await {
        Ok(devices) => devices,
        Err(FritzError::AuthFailed(_)) => {
            // Session expired: refresh SID once and retry.
            let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .get_devices_with_sid(&new_sid)
                .await
                .map_err(|e| e.to_string())?
        }
        Err(err) => return Err(err.to_string()),
    };

    let now_sec = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let samples: Vec<SmartHomeSampleInput> = devices
        .iter()
        .filter(|d| d.present)
        .map(|d| SmartHomeSampleInput {
            ain: d.ain.clone(),
            temp_c: d.temperature_celsius,
            power_w: d.power_watts,
        })
        .collect();
    let _ = state
        .throughput_store
        .record_smarthome_samples(now_sec, &samples);

    Ok(devices)
}

#[tauri::command]
async fn set_smart_home_target_temp(
    app: AppHandle,
    state: State<'_, AppState>,
    ain: String,
    temp_celsius: f32,
) -> Result<f32, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            ain: &'a str,
            temp_celsius: f32,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/smarthome/target-temp",
            &Body {
                ain: &ain,
                temp_celsius,
            },
        )
        .await;
    }

    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|e| e.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;

    match client
        .set_thermostat_target_with_sid(&sid, &ain, temp_celsius)
        .await
    {
        Ok(val) => Ok(val),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .set_thermostat_target_with_sid(&new_sid, &ain, temp_celsius)
                .await
                .map_err(|e| e.to_string())
        }
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
async fn get_smart_home_history(
    app: AppHandle,
    ain: String,
    range: HistoryRange,
    state: State<'_, AppState>,
) -> Result<Vec<SmartHomeHistoryPoint>, String> {
    if let Some((base, token)) = load_collector_config(&app) {
        let encoded_ain = ain.trim().replace(' ', "%20");
        let q = format!(
            "/api/history/smarthome?ain={encoded_ain}&range={}",
            range_query_str(range)
        );
        if let Ok(remote) =
            collector_get_json::<Vec<SmartHomeHistoryPoint>>(&base, &token, &q).await
        {
            return Ok(remote);
        }
    }
    state
        .throughput_store
        .query_smarthome_history(&ain, range)
        .map_err(|e| format!("Could not load smart home history: {e}"))
}

#[tauri::command]
async fn get_dsl_line_info(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<DslLineInfo>, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        return collector_get_json::<Option<DslLineInfo>>(&base, &token, "/api/dsl/info").await;
    }

    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    let info = client
        .get_dsl_line_info()
        .await
        .map_err(|e| e.to_string())?;
    if let Some(ref dsl) = info {
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let _ = state.throughput_store.record_dsl_sample(
            now_sec,
            dsl.downstream_curr_kbps,
            dsl.upstream_curr_kbps,
            dsl.downstream_snr_db,
            dsl.upstream_snr_db,
            dsl.crc_errors,
        );
    }
    Ok(info)
}

#[tauri::command]
async fn get_dsl_history(
    app: AppHandle,
    range: HistoryRange,
    state: State<'_, AppState>,
) -> Result<Vec<DslHistoryPoint>, String> {
    if let Some((base, token)) = load_collector_config(&app) {
        let q = format!("/api/history/dsl?range={}", range_query_str(range));
        if let Ok(remote) = collector_get_json::<Vec<DslHistoryPoint>>(&base, &token, &q).await {
            return Ok(remote);
        }
    }
    state
        .throughput_store
        .query_dsl_history(range)
        .map_err(|e| format!("Could not load DSL history: {e}"))
}

#[tauri::command]
async fn set_smart_home_switch(
    app: AppHandle,
    state: State<'_, AppState>,
    ain: String,
    turn_on: bool,
) -> Result<bool, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Body<'a> {
            ain: &'a str,
            turn_on: bool,
        }
        return collector_post_json(
            &base,
            &token,
            "/api/smarthome/switch",
            &Body { ain: &ain, turn_on },
        )
        .await;
    }

    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|e| e.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;

    match client.set_switch_state_with_sid(&sid, &ain, turn_on).await {
        Ok(result) => Ok(result),
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .set_switch_state_with_sid(&new_sid, &ain, turn_on)
                .await
                .map_err(|e| e.to_string())
        }
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
async fn get_call_list(app: AppHandle) -> Result<Vec<CallEntry>, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.get_call_list().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_phonebook_contacts(app: AppHandle) -> Result<Vec<PhonebookContact>, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .get_phonebook_contacts()
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_tam_overview(app: AppHandle) -> Result<TamOverview, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    let (tams, messages) = client.get_tam_messages().await.map_err(|e| e.to_string())?;
    Ok(TamOverview { tams, messages })
}

#[tauri::command]
async fn get_tam_message_audio(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<String, String> {
    if let Some((base, token)) = load_live_proxy_config(&app) {
        let mut encoded = String::new();
        for b in path.as_bytes() {
            match *b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    encoded.push(*b as char);
                }
                _ => encoded.push_str(&format!("%{:02X}", b)),
            }
        }
        let q = format!("/api/telephony/tam/audio?path={encoded}");
        return collector_get_json::<String>(&base, &token, &q).await;
    }

    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|e| e.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;

    let bytes = match client.download_bytes_with_sid(&sid, &path).await {
        Ok(b) => b,
        Err(FritzError::AuthFailed(_)) => {
            let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .download_bytes_with_sid(&new_sid, &path)
                .await
                .map_err(|e| e.to_string())?
        }
        Err(err) => return Err(err.to_string()),
    };

    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:audio/wav;base64,{encoded}"))
}

#[tauri::command]
async fn mark_tam_message(
    app: AppHandle,
    tam_index: u32,
    message_index: u32,
    marked_as_read: bool,
) -> Result<(), String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .mark_tam_message(tam_index, message_index, marked_as_read)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_tam_message(
    app: AppHandle,
    tam_index: u32,
    message_index: u32,
) -> Result<(), String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .delete_tam_message(tam_index, message_index)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn get_callmonitor_status(state: State<'_, AppState>) -> CallMonitorStatus {
    state
        .callmonitor_status
        .lock()
        .map(|g| g.clone())
        .unwrap_or(CallMonitorStatus {
            connected: false,
            host: String::new(),
            last_error: None,
        })
}

fn render_qr_svg(payload: &str) -> Option<String> {
    let code = QrCode::new(payload.as_bytes()).ok()?;
    let svg_str = code
        .render()
        .min_dimensions(168, 168)
        .dark_color(svg::Color("#14181d"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Some(svg_str)
}

#[tauri::command]
async fn get_wlan_networks(app: AppHandle) -> Result<Vec<WlanNetworkView>, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    let list = client
        .get_wlan_networks()
        .await
        .map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .map(|info| {
            let qr_svg = info.wifi_qr_payload.as_deref().and_then(render_qr_svg);
            WlanNetworkView { info, qr_svg }
        })
        .collect())
}

#[tauri::command]
async fn set_wlan_enabled(
    app: AppHandle,
    service_index: u8,
    enabled: bool,
) -> Result<Vec<WlanNetworkView>, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client
        .set_wlan_enabled(service_index, enabled)
        .await
        .map_err(|e| e.to_string())?;
    let list = client
        .get_wlan_networks()
        .await
        .map_err(|e| e.to_string())?;
    Ok(list
        .into_iter()
        .map(|info| {
            let qr_svg = info.wifi_qr_payload.as_deref().and_then(render_qr_svg);
            WlanNetworkView { info, qr_svg }
        })
        .collect())
}

#[tauri::command]
fn get_autostart_enabled(app: AppHandle) -> Result<bool, String> {
    if app_monitor::is_elevated_autostart_enabled() {
        return Ok(true);
    }
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("Could not read auto-start status: {e}"))
}

#[tauri::command]
fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    #[cfg(debug_assertions)]
    if enabled {
        return Err(
            "Auto-start is disabled in development builds to prevent launching the development binary without the Vite server at system startup. Enable it in the installed release version."
                .into(),
        );
    }

    let start_as_admin = settings_store(&app)
        .and_then(|s| s.load().map_err(|e| e.to_string()))
        .map(|cfg| cfg.start_as_admin)
        .unwrap_or(false);

    let manager = app.autolaunch();
    if enabled {
        if start_as_admin && cfg!(target_os = "windows") {
            match app_monitor::enable_elevated_autostart() {
                Ok(()) => {
                    let _ = manager.disable();
                    return Ok(true);
                }
                Err(_) => {
                    manager
                        .enable()
                        .map_err(|e| format!("Could not enable auto-start: {e}"))?;
                }
            }
        } else {
            let _ = app_monitor::disable_elevated_autostart();
            manager
                .enable()
                .map_err(|e| format!("Could not enable auto-start: {e}"))?;
        }
    } else {
        let _ = manager.disable();
        app_monitor::disable_elevated_autostart()?;
    }

    Ok(app_monitor::is_elevated_autostart_enabled()
        || manager.is_enabled().unwrap_or(false))
}

#[tauri::command]
fn set_start_as_admin(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let store = settings_store(&app)?;
    let mut settings = store
        .load()
        .map_err(|e| format!("Could not load settings: {e}"))?;
    settings.start_as_admin = enabled;
    store
        .save(&settings)
        .map_err(|e| format!("Could not save settings: {e}"))?;

    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    {
        let manager = app.autolaunch();
        let has_normal = manager.is_enabled().unwrap_or(false);
        let has_elevated = app_monitor::is_elevated_autostart_enabled();
        if has_normal || has_elevated {
            if enabled {
                if app_monitor::enable_elevated_autostart().is_ok() {
                    let _ = manager.disable();
                }
            } else {
                let _ = app_monitor::disable_elevated_autostart();
                let _ = manager.enable();
            }
        }
    }

    Ok(enabled)
}

#[tauri::command]
async fn get_device_log(app: AppHandle) -> Result<Vec<DeviceLogEntry>, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.get_device_log().await.map_err(|e| e.to_string())
}

fn sanitize_dial_target(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a phone number.".into());
    }
    let cleaned: String = if trimmed.contains('@') {
        trimmed
            .chars()
            .filter(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '+' | '*' | '#' | '@' | '.' | '-' | '_')
            })
            .collect()
    } else {
        trimmed
            .chars()
            .filter(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#'))
            .collect()
    };

    if cleaned.is_empty() || cleaned.len() > 128 {
        return Err("Invalid phone number or SIP address.".into());
    }
    Ok(cleaned)
}

fn launch_dialer_uri(scheme: &str, target: &str) -> Result<(), String> {
    let normalized_scheme = match scheme {
        "sip" => "sip",
        "callto" => "callto",
        _ => "tel",
    };
    let uri = format!("{normalized_scheme}:{target}");

    #[cfg(target_os = "windows")]
    let spawn_res = std::process::Command::new("explorer.exe").arg(&uri).spawn();

    #[cfg(target_os = "macos")]
    let spawn_res = std::process::Command::new("open").arg(&uri).spawn();

    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let spawn_res = std::process::Command::new("xdg-open").arg(&uri).spawn();

    spawn_res
        .map(|_| ())
        .map_err(|e| format!("Could not launch URI handler ({normalized_scheme}:) {e}"))
}

fn launch_dialer_exe(exe_path: &str, target: &str) -> Result<(), String> {
    let path = std::path::Path::new(exe_path);
    if !path.is_file() {
        return Err(format!("SIP client not found: {exe_path}"));
    }
    std::process::Command::new(path)
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not launch SIP client: {e}"))
}

#[tauri::command]
fn dial_number(app: AppHandle, number: String) -> Result<String, String> {
    let target = sanitize_dial_target(&number)?;
    let settings = settings_store(&app)?
        .load()
        .map_err(|e| format!("Could not load settings: {e}"))?;

    let exe = settings.dialer_exe_path.trim();
    if settings.dialer_mode == "executable" {
        if exe.is_empty() {
            return Err(
                "No SIP client program path configured (see Connection -> SIP client).".into(),
            );
        }
        launch_dialer_exe(exe, &target)?;
        let exe_name = std::path::Path::new(exe)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("SIP-Client");
        return Ok(format!("Sent {target} to {exe_name}."));
    }

    match launch_dialer_uri(&settings.dialer_scheme, &target) {
        Ok(()) => Ok(format!(
            "Sent {}:{} to the system handler.",
            settings.dialer_scheme, target
        )),
        Err(uri_err) => {
            if !exe.is_empty() {
                launch_dialer_exe(exe, &target)?;
                let exe_name = std::path::Path::new(exe)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("SIP-Client");
                Ok(format!("Sent {target} to {exe_name} using the fallback."))
            } else {
                Err(uri_err)
            }
        }
    }
}

#[tauri::command]
fn send_test_notification(app: AppHandle) -> Result<(), String> {
    app.notification()
        .builder()
        .title("FritzBoxApp")
        .body("Desktop notifications are enabled.")
        .show()
        .map_err(|e| format!("Could not send notification: {e}"))
}

#[tauri::command]
fn get_app_monitor_snapshot(state: State<'_, AppState>) -> AppMonitorSnapshot {
    state.app_monitor.current_snapshot()
}

#[tauri::command]
fn get_app_usage_history(
    range: HistoryRange,
    state: State<'_, AppState>,
) -> Result<AppUsageResponse, String> {
    state
        .throughput_store
        .query_app_usage(range)
        .map_err(|e| format!("Could not load app data usage: {e}"))
}

#[tauri::command]
fn get_app_change_events(
    limit: Option<usize>,
    state: State<'_, AppState>,
) -> Result<Vec<AppChangeEvent>, String> {
    state
        .throughput_store
        .query_app_change_events(limit.unwrap_or(200))
        .map_err(|e| format!("Could not load change log: {e}"))
}

#[tauri::command]
fn acknowledge_app_change_event(id: i64, state: State<'_, AppState>) -> Result<(), String> {
    state
        .throughput_store
        .acknowledge_app_change_event(id)
        .map_err(|e| format!("Could not acknowledge event: {e}"))
}

#[tauri::command]
fn acknowledge_all_app_change_events(state: State<'_, AppState>) -> Result<(), String> {
    state
        .throughput_store
        .acknowledge_all_app_change_events()
        .map_err(|e| format!("Could not acknowledge events: {e}"))
}

#[tauri::command]
fn get_app_fingerprints(state: State<'_, AppState>) -> Result<Vec<AppFingerprint>, String> {
    state
        .throughput_store
        .query_app_fingerprints()
        .map_err(|e| format!("Could not load application list: {e}"))
}

#[tauri::command]
fn restart_as_administrator(app: AppHandle) -> Result<(), String> {
    app_monitor::stop_etw_session();
    app_monitor::restart_elevated()?;
    app.exit(0);
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "Open FritzBoxApp", true, None::<&str>)?;
    let reconnect_item = MenuItem::with_id(
        app,
        "reconnect",
        "Request a new IP address",
        true,
        None::<&str>,
    )?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &reconnect_item, &quit_item])?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .menu(&menu)
        .tooltip("FritzBoxApp")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "reconnect" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Ok(config) = build_saved_config(&handle) {
                        if let Ok(client) = Tr064Client::new(config) {
                            let body = match client.reconnect_internet().await {
                                Ok(_) => "Internet reconnect started. Requesting a new IP address.",
                                Err(_) => "Could not start reconnect.",
                            };
                            let _ = handle
                                .notification()
                                .builder()
                                .title("FritzBoxApp")
                                .body(body)
                                .show();
                        }
                    }
                });
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }

    builder.build(app)?;
    Ok(())
}

fn spawn_router_restart_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        let mut checked_startup_schedule = false;
        loop {
            interval.tick().await;

            let Ok(store) = settings_store(&app) else {
                continue;
            };
            let Ok(mut settings) = store.load() else {
                continue;
            };
            let schedule = &mut settings.router_restart_schedule;
            if !schedule.enabled {
                continue;
            }

            let now = unix_time_seconds();
            let interval_seconds = (schedule.interval_hours.clamp(
                MIN_ROUTER_RESTART_INTERVAL_HOURS,
                MAX_ROUTER_RESTART_INTERVAL_HOURS,
            ) as i64)
                * 3_600;
            if !checked_startup_schedule {
                checked_startup_schedule = true;
                if schedule
                    .next_restart_at_unix
                    .is_some_and(|next_restart| next_restart <= now)
                {
                    // A missed restart is skipped. Never reboot immediately just because the
                    // app was closed when the scheduled time passed.
                    schedule.next_restart_at_unix = Some(now + interval_seconds);
                    let _ = store.save(&settings);
                    continue;
                }
            }
            let Some(next_restart) = schedule.next_restart_at_unix else {
                schedule.next_restart_at_unix = Some(now + interval_seconds);
                let _ = store.save(&settings);
                continue;
            };
            if now < next_restart {
                continue;
            }

            // Move the deadline before the network call so a timeout or app restart cannot
            // cause repeated reboot requests every scheduler tick.
            schedule.next_restart_at_unix = Some(now + interval_seconds);
            schedule.last_attempt_at_unix = Some(now);
            schedule.last_error = None;
            if store.save(&settings).is_err() {
                continue;
            }

            let result = async {
                let config = build_saved_config(&app)?;
                let client = Tr064Client::new(config).map_err(|error| error.to_string())?;
                client
                    .reboot_router()
                    .await
                    .map_err(|error| error.to_string())
            }
            .await;

            let Ok(mut latest_settings) = store.load() else {
                continue;
            };
            let latest_schedule = &mut latest_settings.router_restart_schedule;
            let notification_body = match result {
                Ok(()) => {
                    latest_schedule.last_success_at_unix = Some(now);
                    latest_schedule.last_error = None;
                    "The restart request was accepted. Network access will be interrupted while the FRITZ!Box restarts.".to_string()
                }
                Err(error) => {
                    latest_schedule.last_error = Some(error.clone());
                    format!("The automatic restart could not be confirmed: {error}")
                }
            };
            let restart_snapshot = latest_schedule.clone();
            let notify = latest_settings.desktop_notifications;
            let _ = store.save(&latest_settings);
            let _ = app.emit("router-restart-schedule-updated", restart_snapshot);

            if notify {
                let _ = app
                    .notification()
                    .builder()
                    .title("Automatic FRITZ!Box restart")
                    .body(notification_body)
                    .show();
            }
        }
    });
}

fn format_mbit_tooltip(bytes_per_sec: u64) -> String {
    let mbit = (bytes_per_sec as f64 * 8.0) / 1_000_000.0;
    format!("{mbit:.1} Mbit/s")
}

fn spawn_throughput_poller(app: AppHandle, store: Arc<ThroughputStore>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let sample_res = if let Some((base, token)) = load_live_proxy_config(&app) {
                collector_get_json::<ThroughputSample>(&base, &token, "/api/throughput/latest")
                    .await
                    .ok()
            } else {
                let Ok(config) = build_saved_config(&app) else {
                    continue;
                };
                if config.normalized_host().is_empty() {
                    continue;
                }
                let Ok(client) = Tr064Client::new(config) else {
                    continue;
                };
                match client.get_throughput_sample().await {
                    Ok(sample) => {
                        let ts_sec = (sample.timestamp_ms / 1000) as i64;
                        let _ = store.record_sample(
                            ts_sec,
                            sample.downstream_bytes_per_sec,
                            sample.upstream_bytes_per_sec,
                        );
                        if let (Some(rx), Some(tx)) =
                            (sample.total_bytes_received, sample.total_bytes_sent)
                        {
                            let _ = store.record_volume_counters(ts_sec, rx, tx);
                        }
                        Some(sample)
                    }
                    Err(_) => None,
                }
            };

            if let Some(sample) = sample_res {
                if let Some(tray) = app.tray_by_id("main-tray") {
                    let tip = format!(
                        "FritzBoxApp — ↓ {} · ↑ {}",
                        format_mbit_tooltip(sample.downstream_bytes_per_sec),
                        format_mbit_tooltip(sample.upstream_bytes_per_sec)
                    );
                    let _ = tray.set_tooltip(Some(tip));
                }
                let _ = app.emit("throughput-sample", sample);
            }
        }
    });
}

fn spawn_hosts_poller(app: AppHandle, store: Arc<ThroughputStore>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            let hosts_opt = if let Some((base, token)) = load_live_proxy_config(&app) {
                collector_get_json::<Vec<NetworkHost>>(&base, &token, "/api/hosts")
                    .await
                    .ok()
            } else {
                let Ok(config) = build_saved_config(&app) else {
                    continue;
                };
                if config.normalized_host().is_empty() || config.password.is_empty() {
                    continue;
                }
                let Ok(client) = Tr064Client::new(config) else {
                    continue;
                };
                client.get_network_hosts().await.ok()
            };

            if let Some(hosts) = hosts_opt {
                let now_sec = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let snapshots: Vec<HostSnapshot> = hosts
                    .iter()
                    .map(|h| HostSnapshot {
                        mac: h.mac_address.clone(),
                        name: h.name.clone(),
                        ip_address: h.ip_address.clone(),
                        active: h.active,
                    })
                    .collect();

                if let Ok(new_devices) = store.record_hosts_snapshot(now_sec, &snapshots) {
                    if !new_devices.is_empty() {
                        let notify_enabled = settings_store(&app)
                            .and_then(|s| s.load().map_err(|e| e.to_string()))
                            .map(|cfg| cfg.desktop_notifications)
                            .unwrap_or(true);
                        if notify_enabled {
                            for dev in new_devices {
                                let body = format!(
                                    "{} ({}) · {}",
                                    dev.name,
                                    if dev.ip_address.is_empty() {
                                        "No IP address"
                                    } else {
                                        &dev.ip_address
                                    },
                                    dev.mac
                                );
                                let _ = app
                                    .notification()
                                    .builder()
                                    .title("New device on the home network")
                                    .body(body)
                                    .show();
                            }
                        }
                    }
                }
            }
        }
    });
}

fn spawn_callmonitor_listener(app: AppHandle, status: Arc<Mutex<CallMonitorStatus>>) {
    tauri::async_runtime::spawn(async move {
        let update_status = |connected: bool, host: String, last_error: Option<String>| {
            let next = CallMonitorStatus {
                connected,
                host,
                last_error,
            };
            if let Ok(mut guard) = status.lock() {
                *guard = next.clone();
            }
            let _ = app.emit("callmonitor-status", next);
        };

        loop {
            let host = build_saved_config(&app)
                .map(|c| c.normalized_host())
                .unwrap_or_default();

            if host.is_empty() {
                update_status(
                    false,
                    String::new(),
                    Some("No FRITZ!Box configured.".into()),
                );
                tokio::time::sleep(Duration::from_secs(10)).await;
                continue;
            }

            let addr = format!("{host}:1012");
            match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr)).await {
                Ok(Ok(stream)) => {
                    update_status(true, host.clone(), None);
                    let mut lines = BufReader::new(stream).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        if let Some(ev) = parse_callmonitor_line(&line) {
                            if ev.kind == fritz_api::CallMonitorEventKind::Ring {
                                let notify_enabled = settings_store(&app)
                                    .and_then(|s| s.load().map_err(|e| e.to_string()))
                                    .map(|cfg| cfg.desktop_notifications)
                                    .unwrap_or(true);
                                if notify_enabled {
                                    let caller =
                                        ev.caller.as_deref().unwrap_or("Unknown caller ID");
                                    let body = match ev.called.as_deref() {
                                        Some(called) => format!("Call from {caller} to {called}"),
                                        None => format!("Call from {caller}"),
                                    };
                                    let _ = app
                                        .notification()
                                        .builder()
                                        .title("Incoming call")
                                        .body(body)
                                        .show();
                                }
                            }
                            let _ = app.emit("callmonitor-event", ev);
                        }
                    }
                    update_status(
                        false,
                        host,
                        Some("CallMonitor disconnected. Reconnecting...".into()),
                    );
                }
                Ok(Err(err)) => {
                    update_status(
                        false,
                        host,
                        Some(format!(
                            "Port 1012 is unreachable ({err}). If not already enabled, dial #96*5* on a connected phone."
                        )),
                    );
                }
                Err(_) => {
                    update_status(
                        false,
                        host,
                        Some(
                            "Connection to port 1012 timed out. If not already enabled, dial #96*5* on a connected phone."
                                .into(),
                        ),
                    );
                }
            }

            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

fn spawn_app_monitor_poller(
    app: AppHandle,
    store: Arc<ThroughputStore>,
    monitor: Arc<AppMonitorState>,
) {
    let _ = std::thread::Builder::new()
        .name("app-monitor-poller".into())
        .spawn(move || {
            let mut poller = MonitorPoller::new();
            let interval = app_monitor::poll_interval();
            loop {
                let (snapshot, changes) = poller.tick(&monitor, &store);
                let _ = app.emit("app-monitor-snapshot", snapshot);

                if !changes.is_empty() {
                    let notify_enabled = settings_store(&app)
                        .and_then(|s| s.load().map_err(|e| e.to_string()))
                        .map(|cfg| cfg.desktop_notifications)
                        .unwrap_or(true);

                    for ev in changes {
                        let _ = app.emit("app-change-event", &ev);
                        if notify_enabled {
                            let title = format!("Application changed: {}", ev.app_name);
                            let _ = app
                                .notification()
                                .builder()
                                .title(title)
                                .body(ev.summary.clone())
                                .show();
                        }
                    }
                }

                std::thread::sleep(interval);
            }
        });
}

#[cfg(target_os = "windows")]
fn maybe_auto_elevate_at_startup() {
    if app_monitor::is_process_elevated() {
        return;
    }
    let Some(appdata) = std::env::var_os("APPDATA") else {
        return;
    };
    let dir = std::path::PathBuf::from(appdata).join("de.fritzbox.app");
    let store = SettingsStore::new(&dir);
    let should_elevate = store
        .load()
        .map(|cfg| cfg.start_as_admin)
        .unwrap_or(false);
    if should_elevate && app_monitor::restart_elevated().is_ok() {
        std::process::exit(0);
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "windows")]
    maybe_auto_elevate_at_startup();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            let app_data_dir = app
                .path()
                .app_data_dir()
                .expect("App data directory unavailable");
            let throughput_store = Arc::new(
                ThroughputStore::open(&app_data_dir).expect("Could not open SQLite database"),
            );
            let callmonitor_status = Arc::new(Mutex::new(CallMonitorStatus {
                connected: false,
                host: String::new(),
                last_error: None,
            }));
            let app_monitor = Arc::new(AppMonitorState::new());

            app.manage(AppState {
                throughput_store: Arc::clone(&throughput_store),
                aha_sid: Mutex::new(None),
                callmonitor_status: Arc::clone(&callmonitor_status),
                app_monitor: Arc::clone(&app_monitor),
            });

            setup_tray(app.handle())?;
            spawn_router_restart_scheduler(app.handle().clone());
            spawn_throughput_poller(app.handle().clone(), Arc::clone(&throughput_store));
            spawn_hosts_poller(app.handle().clone(), Arc::clone(&throughput_store));
            spawn_callmonitor_listener(app.handle().clone(), callmonitor_status);
            app_monitor::start_etw_thread(Arc::clone(&app_monitor));
            spawn_app_monitor_poller(app.handle().clone(), throughput_store, app_monitor);
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let should_minimize = settings_store(window.app_handle())
                    .and_then(|s| s.load().map_err(|e| e.to_string()))
                    .map(|cfg| cfg.minimize_to_tray)
                    .unwrap_or(true);

                if should_minimize {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            load_connection_settings,
            save_connection_settings,
            clear_stored_password,
            test_fritz_connection,
            test_collector_server,
            get_internet_status,
            get_throughput_sample,
            get_throughput_history,
            get_volume_history,
            get_network_hosts,
            wake_on_lan,
            set_host_wan_access,
            get_device_presence,
            reconnect_internet,
            block_phone_number,
            get_system_status,
            get_dns_filter,
            set_dns_filter_enabled,
            set_dns_filter_auto_update,
            upsert_dns_filter_domain,
            remove_dns_filter_domain,
            create_dns_filter_list,
            update_dns_filter_list,
            set_dns_filter_list_enabled,
            remove_dns_filter_list,
            open_router_page,
            get_smart_home_devices,
            set_smart_home_switch,
            set_smart_home_target_temp,
            get_smart_home_history,
            get_dsl_line_info,
            get_dsl_history,
            get_call_list,
            get_phonebook_contacts,
            get_tam_overview,
            get_tam_message_audio,
            mark_tam_message,
            delete_tam_message,
            get_callmonitor_status,
            get_wlan_networks,
            set_wlan_enabled,
            get_autostart_enabled,
            set_autostart_enabled,
            set_start_as_admin,
            get_device_log,
            get_router_restart_schedule,
            save_router_restart_schedule,
            dial_number,
            send_test_notification,
            get_app_monitor_snapshot,
            get_app_usage_history,
            get_app_change_events,
            acknowledge_app_change_event,
            acknowledge_all_app_change_events,
            get_app_fingerprints,
            restart_as_administrator,
        ])
        .build(tauri::generate_context!())
        .expect("Failed to initialize FritzBoxApp");

    app.run(|_app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            app_monitor::stop_etw_session();
        }
    });
}
