use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use fritz_api::aha::AhaClient;
use fritz_api::callmonitor::parse_callmonitor_line;
use fritz_api::tr064::Tr064Client;
use fritz_api::{
    CallEntry, DeviceLogEntry, DnsFilterSnapshot, DslLineInfo, FritzConfig, FritzError,
    InternetStatus, NetworkHost, PhonebookContact, SmartHomeDevice, SystemStatus, TamInfo,
    TamMessage, ThroughputSample, WlanNetworkInfo,
};
use fritz_store::{
    DevicePresence, DslHistoryPoint, HistoryRange, HistoryResponse, HostSnapshot,
    SmartHomeHistoryPoint, SmartHomeSampleInput, ThroughputStore, VolumeHistoryResponse,
};
use qrcode::render::svg;
use qrcode::QrCode;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::sync::{broadcast, Mutex, RwLock};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::StreamExt;
use tower_http::services::{ServeDir, ServeFile};

type ApiResult<T> = Result<Json<T>, (StatusCode, String)>;

#[derive(Clone)]
struct ServerEvent {
    name: &'static str,
    data: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CallMonitorStatus {
    connected: bool,
    host: String,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct TamOverview {
    tams: Vec<TamInfo>,
    messages: Vec<TamMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct WlanNetworkView {
    info: WlanNetworkInfo,
    qr_svg: Option<String>,
}

/// Manages a single shared AHA session (SID) + short-lived device cache
/// so multiple clients never hit FRITZ!Box session or rate limits.
struct AhaHub {
    config: FritzConfig,
    sid: Mutex<Option<String>>,
    cache: RwLock<Option<(Instant, Vec<SmartHomeDevice>)>>,
}

impl AhaHub {
    fn new(config: FritzConfig) -> Self {
        Self {
            config,
            sid: Mutex::new(None),
            cache: RwLock::new(None),
        }
    }

    async fn get_devices(&self, force_refresh: bool) -> Result<Vec<SmartHomeDevice>, String> {
        if !force_refresh {
            let guard = self.cache.read().await;
            if let Some((ts, ref devices)) = *guard {
                if ts.elapsed() < Duration::from_secs(30) {
                    return Ok(devices.clone());
                }
            }
        }

        let devices = self.fetch_devices_from_box().await?;
        let mut guard = self.cache.write().await;
        *guard = Some((Instant::now(), devices.clone()));
        Ok(devices)
    }

    async fn fetch_devices_from_box(&self) -> Result<Vec<SmartHomeDevice>, String> {
        let client = AhaClient::new(self.config.clone()).map_err(|e| e.to_string())?;
        let mut sid_guard = self.sid.lock().await;

        let sid = match sid_guard.as_ref() {
            Some(s) => s.clone(),
            None => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                new_sid
            }
        };

        match client.get_devices_with_sid(&sid).await {
            Ok(devices) => Ok(devices),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .get_devices_with_sid(&new_sid)
                    .await
                    .map_err(|e| e.to_string())
            }
            Err(err) => Err(err.to_string()),
        }
    }

    async fn get_dns_filter(&self) -> Result<DnsFilterSnapshot, String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match load_dns_filter_snapshot(&client, &sid).await {
            Ok(snapshot) => Ok(snapshot),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                load_dns_filter_snapshot(&client, &new_sid)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn set_dns_filter_enabled(&self, enabled: bool) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client.set_dns_filter_enabled_with_sid(&sid, enabled).await {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .set_dns_filter_enabled_with_sid(&new_sid, enabled)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn set_dns_filter_auto_update(
        &self,
        enabled: bool,
        interval_seconds: u64,
    ) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client
            .set_dns_filter_auto_update_with_sid(&sid, enabled, interval_seconds)
            .await
        {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .set_dns_filter_auto_update_with_sid(&new_sid, enabled, interval_seconds)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn upsert_dns_filter_domain(
        &self,
        domain: &str,
        action: &str,
        comment: &str,
    ) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client
            .upsert_dns_filter_domain_with_sid(&sid, domain, action, comment)
            .await
        {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .upsert_dns_filter_domain_with_sid(&new_sid, domain, action, comment)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn remove_dns_filter_domain(&self, uid: &str) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client.remove_dns_filter_domain_with_sid(&sid, uid).await {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .remove_dns_filter_domain_with_sid(&new_sid, uid)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn create_dns_filter_list(&self, name: &str, url: &str) -> Result<String, String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client.create_dns_filter_list_with_sid(&sid, name, url).await {
            Ok(uid) => Ok(uid),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .create_dns_filter_list_with_sid(&new_sid, name, url)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn update_dns_filter_list(
        &self,
        uid: &str,
        name: &str,
        url: &str,
    ) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client.update_dns_filter_list_with_sid(&sid, uid, name, url).await {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .update_dns_filter_list_with_sid(&new_sid, uid, name, url)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn set_dns_filter_list_enabled(
        &self,
        uid: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client
            .set_dns_filter_list_enabled_with_sid(&sid, uid, enabled)
            .await
        {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .set_dns_filter_list_enabled_with_sid(&new_sid, uid, enabled)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn remove_dns_filter_list(&self, uid: &str) -> Result<(), String> {
        let client = AhaClient::new(self.config.clone()).map_err(|error| error.to_string())?;
        let mut sid_guard = self.sid.lock().await;
        let sid = match sid_guard.as_ref() {
            Some(sid) => sid.clone(),
            None => {
                let (sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(sid.clone());
                sid
            }
        };
        match client.remove_dns_filter_list_with_sid(&sid, uid).await {
            Ok(()) => Ok(()),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|error| error.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .remove_dns_filter_list_with_sid(&new_sid, uid)
                    .await
                    .map_err(|error| error.to_string())
            }
            Err(error) => Err(error.to_string()),
        }
    }

    async fn set_switch(&self, ain: &str, turn_on: bool) -> Result<bool, String> {
        let client = AhaClient::new(self.config.clone()).map_err(|e| e.to_string())?;
        let mut sid_guard = self.sid.lock().await;

        let sid = match sid_guard.as_ref() {
            Some(s) => s.clone(),
            None => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                new_sid
            }
        };

        let result = match client.set_switch_state_with_sid(&sid, ain, turn_on).await {
            Ok(val) => val,
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .set_switch_state_with_sid(&new_sid, ain, turn_on)
                    .await
                    .map_err(|e| e.to_string())?
            }
            Err(err) => return Err(err.to_string()),
        };

        // Update cached switch state immediately so subsequent reads reflect the change.
        if let Some((_, ref mut devices)) = *self.cache.write().await {
            if let Some(dev) = devices.iter_mut().find(|d| d.ain == ain) {
                dev.switch_on = Some(result);
            }
        }
        Ok(result)
    }

    async fn set_target_temp(&self, ain: &str, temp_celsius: f32) -> Result<f32, String> {
        let client = AhaClient::new(self.config.clone()).map_err(|e| e.to_string())?;
        let mut sid_guard = self.sid.lock().await;

        let sid = match sid_guard.as_ref() {
            Some(s) => s.clone(),
            None => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                new_sid
            }
        };

        let effective = match client
            .set_thermostat_target_with_sid(&sid, ain, temp_celsius)
            .await
        {
            Ok(val) => val,
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .set_thermostat_target_with_sid(&new_sid, ain, temp_celsius)
                    .await
                    .map_err(|e| e.to_string())?
            }
            Err(err) => return Err(err.to_string()),
        };

        if let Some((_, ref mut devices)) = *self.cache.write().await {
            if let Some(dev) = devices.iter_mut().find(|d| d.ain == ain) {
                dev.target_temp_celsius = if effective >= 8.0 {
                    Some(effective)
                } else {
                    None
                };
            }
        }
        Ok(effective)
    }

    async fn download_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        let client = AhaClient::new(self.config.clone()).map_err(|e| e.to_string())?;
        let mut sid_guard = self.sid.lock().await;

        let sid = match sid_guard.as_ref() {
            Some(s) => s.clone(),
            None => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                new_sid
            }
        };

        match client.download_bytes_with_sid(&sid, path).await {
            Ok(b) => Ok(b),
            Err(FritzError::AuthFailed(_)) => {
                let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
                *sid_guard = Some(new_sid.clone());
                client
                    .download_bytes_with_sid(&new_sid, path)
                    .await
                    .map_err(|e| e.to_string())
            }
            Err(err) => Err(err.to_string()),
        }
    }

    async fn logout(&self) {
        let sid = self.sid.lock().await.take();
        if let Some(sid) = sid {
            if let Ok(client) = AhaClient::new(self.config.clone()) {
                let _ = client.logout(&sid).await;
            }
        }
    }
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

struct ServerState {
    store: Arc<ThroughputStore>,
    fritz_config: FritzConfig,
    api_token: Option<String>,
    aha: Arc<AhaHub>,
    latest_throughput: RwLock<Option<ThroughputSample>>,
    hosts_cache: RwLock<Option<(Instant, Vec<NetworkHost>)>>,
    dsl_cache: RwLock<Option<(Instant, Option<DslLineInfo>)>>,
    callmonitor_status: RwLock<CallMonitorStatus>,
    events_tx: broadcast::Sender<ServerEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    fritz_host: String,
    api_version: u8,
}

#[derive(Deserialize)]
struct RangeQuery {
    #[serde(default = "default_range")]
    range: HistoryRange,
}

#[derive(Deserialize)]
struct SmartHomeQuery {
    ain: String,
    #[serde(default = "default_range")]
    range: HistoryRange,
}

#[derive(Deserialize)]
struct RefreshQuery {
    #[serde(default)]
    refresh: bool,
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

#[derive(Deserialize)]
struct PathQuery {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SwitchPayload {
    ain: String,
    turn_on: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TargetTempPayload {
    ain: String,
    temp_celsius: f32,
}

#[derive(Deserialize)]
struct DnsFilterEnabledPayload {
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DnsFilterAutoUpdatePayload {
    enabled: bool,
    interval_seconds: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DnsFilterDomainPayload {
    domain: String,
    action: String,
    comment: String,
}

#[derive(Deserialize)]
struct DnsFilterRemoveDomainPayload {
    uid: String,
}

#[derive(Deserialize)]
struct DnsFilterListCreatePayload {
    name: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DnsFilterListUpdatePayload {
    uid: String,
    name: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DnsFilterListEnabledPayload {
    uid: String,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WolPayload {
    mac_address: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WanAccessPayload {
    ip_address: String,
    disallow: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WlanEnabledPayload {
    service_index: u8,
    enabled: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TamMarkPayload {
    tam_index: u32,
    message_index: u32,
    marked_as_read: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TamDeletePayload {
    tam_index: u32,
    message_index: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockNumberPayload {
    number: String,
    label: String,
}

fn default_range() -> HistoryRange {
    HistoryRange::Day
}

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn env_bool(key: &str, default: bool) -> bool {
    std::env::var(key)
        .ok()
        .map(|v| {
            matches!(
                v.trim().to_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(default)
}

fn check_auth(headers: &HeaderMap, expected: &Option<String>) -> Result<(), (StatusCode, String)> {
    check_auth_with_query(headers, None, expected)
}

fn check_auth_with_query(
    headers: &HeaderMap,
    query_token: Option<&str>,
    expected: &Option<String>,
) -> Result<(), (StatusCode, String)> {
    let Some(token) = expected else {
        return Ok(());
    };
    let header_token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim);

    if header_token == Some(token.as_str()) || query_token.map(str::trim) == Some(token.as_str()) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            "API token is invalid or missing.".into(),
        ))
    }
}

fn internal_err<E: std::fmt::Display>(err: E) -> (StatusCode, String) {
    (StatusCode::BAD_GATEWAY, err.to_string())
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

async fn health(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<HealthResponse> {
    check_auth(&headers, &state.api_token)?;
    Ok(Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
        fritz_host: state.fritz_config.host.clone(),
        api_version: 2,
    }))
}

// --- History Endpoints ---

async fn throughput_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RangeQuery>,
) -> ApiResult<HistoryResponse> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_history(q.range)
        .map(Json)
        .map_err(internal_err)
}

async fn volume_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RangeQuery>,
) -> ApiResult<VolumeHistoryResponse> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_volume_history(q.range)
        .map(Json)
        .map_err(internal_err)
}

async fn device_presence(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<Vec<DevicePresence>> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_device_presence()
        .map(Json)
        .map_err(internal_err)
}

async fn smarthome_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<SmartHomeQuery>,
) -> ApiResult<Vec<SmartHomeHistoryPoint>> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_smarthome_history(&q.ain, q.range)
        .map(Json)
        .map_err(internal_err)
}

async fn dsl_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RangeQuery>,
) -> ApiResult<Vec<DslHistoryPoint>> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_dsl_history(q.range)
        .map(Json)
        .map_err(internal_err)
}

// --- Smart Home Hub Endpoints (Single AHA Session) ---

async fn get_smarthome_devices(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RefreshQuery>,
) -> ApiResult<Vec<SmartHomeDevice>> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .get_devices(q.refresh)
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn set_smarthome_switch(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<SwitchPayload>,
) -> ApiResult<bool> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .set_switch(&payload.ain, payload.turn_on)
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn set_smarthome_target_temp(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<TargetTempPayload>,
) -> ApiResult<f32> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .set_target_temp(&payload.ain, payload.temp_celsius)
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn get_dns_filter(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<DnsFilterSnapshot> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .get_dns_filter()
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn set_dns_filter_enabled(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterEnabledPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .set_dns_filter_enabled(payload.enabled)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn set_dns_filter_auto_update(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterAutoUpdatePayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .set_dns_filter_auto_update(payload.enabled, payload.interval_seconds)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn upsert_dns_filter_domain(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterDomainPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .upsert_dns_filter_domain(&payload.domain, &payload.action, &payload.comment)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn remove_dns_filter_domain(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterRemoveDomainPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .remove_dns_filter_domain(&payload.uid)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn create_dns_filter_list(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterListCreatePayload>,
) -> ApiResult<String> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .create_dns_filter_list(&payload.name, &payload.url)
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn update_dns_filter_list(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterListUpdatePayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .update_dns_filter_list(&payload.uid, &payload.name, &payload.url)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn set_dns_filter_list_enabled(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterListEnabledPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .set_dns_filter_list_enabled(&payload.uid, payload.enabled)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn remove_dns_filter_list(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<DnsFilterRemoveDomainPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    state
        .aha
        .remove_dns_filter_list(&payload.uid)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

// --- Live Internet / Throughput / DSL Endpoints ---

async fn get_internet_status(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<InternetStatus> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .get_internet_status()
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn reconnect_internet(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client.reconnect_internet().await.map_err(internal_err)?;
    Ok(Json(()))
}

async fn get_throughput_latest(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<ThroughputSample> {
    check_auth(&headers, &state.api_token)?;
    if let Some(sample) = state.latest_throughput.read().await.clone() {
        return Ok(Json(sample));
    }
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    let sample = client.get_throughput_sample().await.map_err(internal_err)?;
    *state.latest_throughput.write().await = Some(sample.clone());
    Ok(Json(sample))
}

async fn get_dsl_info(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RefreshQuery>,
) -> ApiResult<Option<DslLineInfo>> {
    check_auth(&headers, &state.api_token)?;
    if !q.refresh {
        let guard = state.dsl_cache.read().await;
        if let Some((ts, ref info)) = *guard {
            if ts.elapsed() < Duration::from_secs(120) {
                return Ok(Json(info.clone()));
            }
        }
    }
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    let info = client.get_dsl_line_info().await.map_err(internal_err)?;
    *state.dsl_cache.write().await = Some((Instant::now(), info.clone()));
    Ok(Json(info))
}

// --- Hosts & WLAN Endpoints ---

async fn get_hosts(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RefreshQuery>,
) -> ApiResult<Vec<NetworkHost>> {
    check_auth(&headers, &state.api_token)?;
    if !q.refresh {
        let guard = state.hosts_cache.read().await;
        if let Some((ts, ref hosts)) = *guard {
            if ts.elapsed() < Duration::from_secs(20) {
                return Ok(Json(hosts.clone()));
            }
        }
    }
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    let hosts = client.get_network_hosts().await.map_err(internal_err)?;
    *state.hosts_cache.write().await = Some((Instant::now(), hosts.clone()));
    Ok(Json(hosts))
}

async fn wake_on_lan(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<WolPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .wake_on_lan(&payload.mac_address)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn set_host_wan_access(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<WanAccessPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .set_host_wan_access(&payload.ip_address, payload.disallow)
        .await
        .map_err(internal_err)?;
    if let Some((_, ref mut hosts)) = *state.hosts_cache.write().await {
        if let Some(h) = hosts
            .iter_mut()
            .find(|h| h.ip_address == payload.ip_address)
        {
            h.disallowed = payload.disallow;
        }
    }
    Ok(Json(()))
}

async fn get_wlan_networks(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<Vec<WlanNetworkView>> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    let list = client.get_wlan_networks().await.map_err(internal_err)?;
    Ok(Json(
        list.into_iter()
            .map(|info| {
                let qr_svg = info.wifi_qr_payload.as_deref().and_then(render_qr_svg);
                WlanNetworkView { info, qr_svg }
            })
            .collect(),
    ))
}

async fn set_wlan_enabled(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<WlanEnabledPayload>,
) -> ApiResult<Vec<WlanNetworkView>> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .set_wlan_enabled(payload.service_index, payload.enabled)
        .await
        .map_err(internal_err)?;
    let list = client.get_wlan_networks().await.map_err(internal_err)?;
    Ok(Json(
        list.into_iter()
            .map(|info| {
                let qr_svg = info.wifi_qr_payload.as_deref().and_then(render_qr_svg);
                WlanNetworkView { info, qr_svg }
            })
            .collect(),
    ))
}

// --- System & Event Log Endpoints ---

async fn get_system_status(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<SystemStatus> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .get_system_status()
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn get_device_log(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<Vec<DeviceLogEntry>> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .get_device_log()
        .await
        .map(Json)
        .map_err(internal_err)
}

// --- Telephony Endpoints ---

async fn get_call_list(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<Vec<CallEntry>> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client.get_call_list().await.map(Json).map_err(internal_err)
}

async fn get_phonebook_contacts(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<Vec<PhonebookContact>> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .get_phonebook_contacts()
        .await
        .map(Json)
        .map_err(internal_err)
}

async fn get_tam_overview(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<TamOverview> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    let (tams, messages) = client.get_tam_messages().await.map_err(internal_err)?;
    Ok(Json(TamOverview { tams, messages }))
}

async fn get_tam_audio(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<PathQuery>,
) -> ApiResult<String> {
    check_auth(&headers, &state.api_token)?;
    let bytes = state
        .aha
        .download_bytes(&q.path)
        .await
        .map_err(internal_err)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(Json(format!("data:audio/wav;base64,{encoded}")))
}

async fn mark_tam_message(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<TamMarkPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .mark_tam_message(
            payload.tam_index,
            payload.message_index,
            payload.marked_as_read,
        )
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn delete_tam_message(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<TamDeletePayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .delete_tam_message(payload.tam_index, payload.message_index)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn block_phone_number(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(payload): Json<BlockNumberPayload>,
) -> ApiResult<()> {
    check_auth(&headers, &state.api_token)?;
    let client = Tr064Client::new(state.fritz_config.clone()).map_err(internal_err)?;
    client
        .block_phone_number(&payload.number, &payload.label)
        .await
        .map_err(internal_err)?;
    Ok(Json(()))
}

async fn get_callmonitor_status(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> ApiResult<CallMonitorStatus> {
    check_auth(&headers, &state.api_token)?;
    Ok(Json(state.callmonitor_status.read().await.clone()))
}

// --- Server-Sent Events (Live Throughput & CallMonitor) ---

async fn sse_events(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<TokenQuery>,
) -> Result<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>, (StatusCode, String)>
{
    check_auth_with_query(&headers, q.token.as_deref(), &state.api_token)?;
    let rx = state.events_tx.subscribe();
    let stream = BroadcastStream::new(rx).filter_map(|msg| match msg {
        Ok(ev) => Some(Ok(Event::default().event(ev.name).data(ev.data))),
        Err(_) => None,
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

// --- Background Pollers ---

fn spawn_pollers(state: Arc<ServerState>) {
    // 1. Throughput & Volume every 5s
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            loop {
                interval.tick().await;
                let Ok(client) = Tr064Client::new(st.fritz_config.clone()) else {
                    continue;
                };
                if let Ok(sample) = client.get_throughput_sample().await {
                    let ts = (sample.timestamp_ms / 1000) as i64;
                    let _ = st.store.record_sample(
                        ts,
                        sample.downstream_bytes_per_sec,
                        sample.upstream_bytes_per_sec,
                    );
                    if let (Some(rx), Some(tx)) =
                        (sample.total_bytes_received, sample.total_bytes_sent)
                    {
                        let _ = st.store.record_volume_counters(ts, rx, tx);
                    }
                    *st.latest_throughput.write().await = Some(sample.clone());
                    if let Ok(json) = serde_json::to_string(&sample) {
                        let _ = st.events_tx.send(ServerEvent {
                            name: "throughput-sample",
                            data: json,
                        });
                    }
                }
            }
        });
    }

    // 2. Network Hosts & Presence every 60s
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                interval.tick().await;
                let Ok(client) = Tr064Client::new(st.fritz_config.clone()) else {
                    continue;
                };
                if let Ok(hosts) = client.get_network_hosts().await {
                    let snaps: Vec<HostSnapshot> = hosts
                        .iter()
                        .map(|h| HostSnapshot {
                            mac: h.mac_address.clone(),
                            name: h.name.clone(),
                            ip_address: h.ip_address.clone(),
                            active: h.active,
                        })
                        .collect();
                    let _ = st.store.record_hosts_snapshot(now_sec(), &snaps);
                    *st.hosts_cache.write().await = Some((Instant::now(), hosts));
                }
            }
        });
    }

    // 3. Smart Home telemetry & cache refresh every 60s (via single shared AhaHub)
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            let mut tick_count: u64 = 0;
            loop {
                interval.tick().await;
                tick_count = tick_count.wrapping_add(1);
                if let Ok(devices) = st.aha.get_devices(true).await {
                    // Record SQLite history every 2 minutes to keep DB compact.
                    if tick_count % 2 == 1 {
                        let samples: Vec<SmartHomeSampleInput> = devices
                            .iter()
                            .filter(|d| d.present)
                            .map(|d| SmartHomeSampleInput {
                                ain: d.ain.clone(),
                                temp_c: d.temperature_celsius,
                                power_w: d.power_watts,
                            })
                            .collect();
                        let _ = st.store.record_smarthome_samples(now_sec(), &samples);
                    }
                }
            }
        });
    }

    // 4. DSL Line Diagnostics every 300s (ignored automatically on Cable/Fiber)
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(300));
            loop {
                interval.tick().await;
                let Ok(client) = Tr064Client::new(st.fritz_config.clone()) else {
                    continue;
                };
                if let Ok(dsl_opt) = client.get_dsl_line_info().await {
                    if let Some(ref dsl) = dsl_opt {
                        let _ = st.store.record_dsl_sample(
                            now_sec(),
                            dsl.downstream_curr_kbps,
                            dsl.upstream_curr_kbps,
                            dsl.downstream_snr_db,
                            dsl.upstream_snr_db,
                            dsl.crc_errors,
                        );
                    }
                    *st.dsl_cache.write().await = Some((Instant::now(), dsl_opt));
                }
            }
        });
    }

    // 5. CallMonitor (TCP Port 1012) listener for live call events in WebUI
    {
        let st = Arc::clone(&state);
        tokio::spawn(async move {
            let host = st.fritz_config.normalized_host();
            if host.is_empty() {
                return;
            }
            loop {
                let addr = format!("{host}:1012");
                match tokio::time::timeout(Duration::from_secs(5), TcpStream::connect(&addr)).await
                {
                    Ok(Ok(stream)) => {
                        let next = CallMonitorStatus {
                            connected: true,
                            host: host.clone(),
                            last_error: None,
                        };
                        *st.callmonitor_status.write().await = next.clone();
                        if let Ok(json) = serde_json::to_string(&next) {
                            let _ = st.events_tx.send(ServerEvent {
                                name: "callmonitor-status",
                                data: json,
                            });
                        }

                        let mut lines = BufReader::new(stream).lines();
                        while let Ok(Some(line)) = lines.next_line().await {
                            if let Some(ev) = parse_callmonitor_line(&line) {
                                if let Ok(json) = serde_json::to_string(&ev) {
                                    let _ = st.events_tx.send(ServerEvent {
                                        name: "callmonitor-event",
                                        data: json,
                                    });
                                }
                            }
                        }

                        let disc = CallMonitorStatus {
                            connected: false,
                            host: host.clone(),
                            last_error: Some(
                                "Call monitor connection lost. Reconnecting...".into(),
                            ),
                        };
                        *st.callmonitor_status.write().await = disc.clone();
                        if let Ok(json) = serde_json::to_string(&disc) {
                            let _ = st.events_tx.send(ServerEvent {
                                name: "callmonitor-status",
                                data: json,
                            });
                        }
                    }
                    Ok(Err(err)) => {
                        let next = CallMonitorStatus {
                            connected: false,
                            host: host.clone(),
                            last_error: Some(format!(
                                "Port 1012 is unreachable ({err}). If call monitoring is not enabled yet, dial #96*5* on a connected phone."
                            )),
                        };
                        *st.callmonitor_status.write().await = next;
                    }
                    Err(_) => {
                        let next = CallMonitorStatus {
                            connected: false,
                            host: host.clone(),
                            last_error: Some(
                                "Port 1012 timed out. If call monitoring is not enabled yet, dial #96*5* on a connected phone."
                                    .into(),
                            ),
                        };
                        *st.callmonitor_status.write().await = next;
                    }
                }
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        });
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() {
    let host = std::env::var("FRITZ_HOST").unwrap_or_else(|_| "fritz.box".into());
    let username = std::env::var("FRITZ_USER").unwrap_or_default();
    let password = std::env::var("FRITZ_PASSWORD").unwrap_or_default();
    let use_https = env_bool("FRITZ_USE_HTTPS", false);
    let accept_invalid_certs = env_bool("FRITZ_ACCEPT_INVALID_CERTS", true);
    let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8787".into());
    let data_dir = PathBuf::from(std::env::var("DATA_DIR").unwrap_or_else(|_| "/data".into()));
    let web_dir = PathBuf::from(std::env::var("WEB_DIR").unwrap_or_else(|_| "/app/web".into()));
    let api_token = std::env::var("API_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let store =
        Arc::new(ThroughputStore::open(&data_dir).expect("Could not open the SQLite database"));

    let fritz_config = FritzConfig {
        host: host.clone(),
        username,
        password,
        use_https,
        accept_invalid_certs,
    };

    let (events_tx, _) = broadcast::channel(64);
    let aha = Arc::new(AhaHub::new(fritz_config.clone()));

    let state = Arc::new(ServerState {
        store,
        fritz_config: fritz_config.clone(),
        api_token,
        aha: Arc::clone(&aha),
        latest_throughput: RwLock::new(None),
        hosts_cache: RwLock::new(None),
        dsl_cache: RwLock::new(None),
        callmonitor_status: RwLock::new(CallMonitorStatus {
            connected: false,
            host,
            last_error: None,
        }),
        events_tx,
    });

    spawn_pollers(Arc::clone(&state));

    let mut app = Router::new()
        .route("/api/health", get(health))
        .route("/api/events", get(sse_events))
        // History
        .route("/api/history/throughput", get(throughput_history))
        .route("/api/history/volume", get(volume_history))
        .route("/api/history/presence", get(device_presence))
        .route("/api/history/smarthome", get(smarthome_history))
        .route("/api/history/dsl", get(dsl_history))
        // Smart Home (central single AHA session)
        .route("/api/smarthome/devices", get(get_smarthome_devices))
        .route("/api/smarthome/switch", post(set_smarthome_switch))
        .route(
            "/api/smarthome/target-temp",
            post(set_smarthome_target_temp),
        )
        // DNS filter controls (FRITZ!OS private API)
        .route("/api/dnsfilter", get(get_dns_filter))
        .route("/api/dnsfilter/enabled", post(set_dns_filter_enabled))
        .route(
            "/api/dnsfilter/auto-update",
            post(set_dns_filter_auto_update),
        )
        .route("/api/dnsfilter/domains", post(upsert_dns_filter_domain))
        .route(
            "/api/dnsfilter/domains/remove",
            post(remove_dns_filter_domain),
        )
        // DNS filter list management (in-app, FRITZ!OS private API)
        .route("/api/dnsfilter/lists", post(create_dns_filter_list))
        .route("/api/dnsfilter/lists/update", post(update_dns_filter_list))
        .route("/api/dnsfilter/lists/enabled", post(set_dns_filter_list_enabled))
        .route("/api/dnsfilter/lists/remove", post(remove_dns_filter_list))
        // Internet & Throughput & DSL
        .route("/api/internet/status", get(get_internet_status))
        .route("/api/internet/reconnect", post(reconnect_internet))
        .route("/api/throughput/latest", get(get_throughput_latest))
        .route("/api/dsl/info", get(get_dsl_info))
        // Hosts & WLAN
        .route("/api/hosts", get(get_hosts))
        .route("/api/hosts/wol", post(wake_on_lan))
        .route("/api/hosts/wan-access", post(set_host_wan_access))
        .route("/api/wlan", get(get_wlan_networks))
        .route("/api/wlan/enabled", post(set_wlan_enabled))
        // System
        .route("/api/system/status", get(get_system_status))
        .route("/api/system/log", get(get_device_log))
        // Telephony
        .route("/api/telephony/calls", get(get_call_list))
        .route("/api/telephony/contacts", get(get_phonebook_contacts))
        .route("/api/telephony/tam", get(get_tam_overview))
        .route("/api/telephony/tam/audio", get(get_tam_audio))
        .route("/api/telephony/tam/mark", post(mark_tam_message))
        .route("/api/telephony/tam/delete", post(delete_tam_message))
        .route("/api/telephony/block", post(block_phone_number))
        .route(
            "/api/telephony/callmonitor/status",
            get(get_callmonitor_status),
        )
        .with_state(state);

    // Serve built Vue WebUI if present
    let resolved_web_dir = if web_dir.join("index.html").is_file() {
        Some(web_dir)
    } else if PathBuf::from("dist/index.html").is_file() {
        Some(PathBuf::from("dist"))
    } else {
        None
    };

    if let Some(dir) = resolved_web_dir {
        println!("Serving WebUI from: {}", dir.display());
        let index_file = dir.join("index.html");
        app = app.fallback_service(ServeDir::new(dir).fallback(ServeFile::new(index_file)));
    }

    let addr: SocketAddr = bind_addr
        .parse()
        .expect("BIND_ADDR must be a valid socket address (for example, 0.0.0.0:8787)");
    println!("FritzBoxApp server running at http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Could not bind the port");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await
        .expect("HTTP server error");

    // Cleanly log out the shared AHA session on exit.
    aha.logout().await;
}
