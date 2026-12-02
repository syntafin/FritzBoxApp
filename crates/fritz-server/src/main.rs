use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use fritz_api::aha::AhaClient;
use fritz_api::tr064::Tr064Client;
use fritz_api::{FritzConfig, FritzError};
use fritz_store::{
    DevicePresence, DslHistoryPoint, HistoryRange, HistoryResponse, HostSnapshot,
    SmartHomeHistoryPoint, SmartHomeSampleInput, ThroughputStore, VolumeHistoryResponse,
};
use serde::{Deserialize, Serialize};

struct ServerState {
    store: Arc<ThroughputStore>,
    fritz_host: String,
    api_token: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HealthResponse {
    ok: bool,
    version: &'static str,
    fritz_host: String,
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
        .map(|v| matches!(v.trim().to_lowercase().as_str(), "1" | "true" | "yes" | "on"))
        .unwrap_or(default)
}

fn check_auth(headers: &HeaderMap, expected: &Option<String>) -> Result<(), StatusCode> {
    let Some(token) = expected else {
        return Ok(());
    };
    let provided = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(str::trim);

    if provided == Some(token.as_str()) {
        Ok(())
    } else {
        Err(StatusCode::UNAUTHORIZED)
    }
}

async fn health(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<HealthResponse>, StatusCode> {
    check_auth(&headers, &state.api_token)?;
    Ok(Json(HealthResponse {
        ok: true,
        version: env!("CARGO_PKG_VERSION"),
        fritz_host: state.fritz_host.clone(),
    }))
}

async fn throughput_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RangeQuery>,
) -> Result<Json<HistoryResponse>, StatusCode> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_history(q.range)
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn volume_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RangeQuery>,
) -> Result<Json<VolumeHistoryResponse>, StatusCode> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_volume_history(q.range)
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn device_presence(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<DevicePresence>>, StatusCode> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_device_presence()
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn smarthome_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<SmartHomeQuery>,
) -> Result<Json<Vec<SmartHomeHistoryPoint>>, StatusCode> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_smarthome_history(&q.ain, q.range)
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn dsl_history(
    State(state): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<RangeQuery>,
) -> Result<Json<Vec<DslHistoryPoint>>, StatusCode> {
    check_auth(&headers, &state.api_token)?;
    state
        .store
        .query_dsl_history(q.range)
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

fn spawn_pollers(config: FritzConfig, store: Arc<ThroughputStore>) {
    // 1. Throughput & Volume every 5s
    {
        let cfg = config.clone();
        let st = Arc::clone(&store);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            loop {
                interval.tick().await;
                let Ok(client) = Tr064Client::new(cfg.clone()) else {
                    continue;
                };
                if let Ok(sample) = client.get_throughput_sample().await {
                    let ts = (sample.timestamp_ms / 1000) as i64;
                    let _ = st.record_sample(
                        ts,
                        sample.downstream_bytes_per_sec,
                        sample.upstream_bytes_per_sec,
                    );
                    if let (Some(rx), Some(tx)) =
                        (sample.total_bytes_received, sample.total_bytes_sent)
                    {
                        let _ = st.record_volume_counters(ts, rx, tx);
                    }
                }
            }
        });
    }

    // 2. Network Hosts & Presence every 60s
    {
        let cfg = config.clone();
        let st = Arc::clone(&store);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            loop {
                interval.tick().await;
                let Ok(client) = Tr064Client::new(cfg.clone()) else {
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
                    let _ = st.record_hosts_snapshot(now_sec(), &snaps);
                }
            }
        });
    }

    // 3. Smart Home telemetry every 120s
    {
        let cfg = config.clone();
        let st = Arc::clone(&store);
        let sid_cache: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(120));
            loop {
                interval.tick().await;
                let Ok(client) = AhaClient::new(cfg.clone()) else {
                    continue;
                };
                let cached = sid_cache.lock().ok().and_then(|g| g.clone());
                let sid = match cached {
                    Some(s) => s,
                    None => match client.login().await {
                        Ok((s, _)) => {
                            if let Ok(mut g) = sid_cache.lock() {
                                *g = Some(s.clone());
                            }
                            s
                        }
                        Err(_) => continue,
                    },
                };

                let devices = match client.get_devices_with_sid(&sid).await {
                    Ok(d) => d,
                    Err(FritzError::AuthFailed(_)) => match client.login().await {
                        Ok((new_sid, _)) => {
                            if let Ok(mut g) = sid_cache.lock() {
                                *g = Some(new_sid.clone());
                            }
                            match client.get_devices_with_sid(&new_sid).await {
                                Ok(d) => d,
                                Err(_) => continue,
                            }
                        }
                        Err(_) => continue,
                    },
                    Err(_) => continue,
                };

                let samples: Vec<SmartHomeSampleInput> = devices
                    .iter()
                    .filter(|d| d.present)
                    .map(|d| SmartHomeSampleInput {
                        ain: d.ain.clone(),
                        temp_c: d.temperature_celsius,
                        power_w: d.power_watts,
                    })
                    .collect();
                let _ = st.record_smarthome_samples(now_sec(), &samples);
            }
        });
    }

    // 4. DSL Line Diagnostics every 300s (ignored automatically on Cable/Fiber)
    {
        let cfg = config;
        let st = store;
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(300));
            loop {
                interval.tick().await;
                let Ok(client) = Tr064Client::new(cfg.clone()) else {
                    continue;
                };
                if let Ok(Some(dsl)) = client.get_dsl_line_info().await {
                    let _ = st.record_dsl_sample(
                        now_sec(),
                        dsl.downstream_curr_kbps,
                        dsl.upstream_curr_kbps,
                        dsl.downstream_snr_db,
                        dsl.upstream_snr_db,
                        dsl.crc_errors,
                    );
                }
            }
        });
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
    let api_token = std::env::var("API_TOKEN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let store = Arc::new(
        ThroughputStore::open(&data_dir).expect("SQLite-Datenbank konnte nicht geöffnet werden"),
    );

    let fritz_config = FritzConfig {
        host: host.clone(),
        username,
        password,
        use_https,
        accept_invalid_certs,
    };

    spawn_pollers(fritz_config, Arc::clone(&store));

    let state = Arc::new(ServerState {
        store,
        fritz_host: host,
        api_token,
    });

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/history/throughput", get(throughput_history))
        .route("/api/history/volume", get(volume_history))
        .route("/api/history/presence", get(device_presence))
        .route("/api/history/smarthome", get(smarthome_history))
        .route("/api/history/dsl", get(dsl_history))
        .with_state(state);

    let addr: SocketAddr = bind_addr
        .parse()
        .expect("BIND_ADDR muss ein gültiges Socket-Format haben (z. B. 0.0.0.0:8787)");
    println!("FritzBoxApp Collector-Server läuft auf http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("Port konnte nicht gebunden werden");
    axum::serve(listener, app).await.expect("HTTP-Server-Fehler");
}
