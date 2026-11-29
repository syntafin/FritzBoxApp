mod secrets;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use fritz_api::aha::AhaClient;
use fritz_api::callmonitor::parse_callmonitor_line;
use fritz_api::tr064::Tr064Client;
use fritz_api::{
    CallEntry, ConnectionTestReport, DeviceLogEntry, FritzConfig, FritzError, InternetStatus,
    NetworkHost, PhonebookContact, SmartHomeDevice, SystemStatus, TamInfo, TamMessage,
    ThroughputSample, WlanNetworkInfo,
};
use fritz_store::{
    ConnectionSettings, HistoryRange, HistoryResponse, SettingsStore, ThroughputStore,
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
}

fn default_true() -> bool {
    true
}

fn settings_store(app: &AppHandle) -> Result<SettingsStore, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("App-Datenverzeichnis nicht verfügbar: {e}"))?;
    Ok(SettingsStore::new(&dir))
}

fn build_saved_config(app: &AppHandle) -> Result<FritzConfig, String> {
    let store = settings_store(app)?;
    let settings = store
        .load()
        .map_err(|e| format!("Einstellungen konnten nicht geladen werden: {e}"))?;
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
        .map_err(|e| format!("Einstellungen konnten nicht geladen werden: {e}"))?;
    let has_stored_password = secrets::load_password()?.is_some();

    Ok(LoadedSettings {
        host: settings.host,
        username: settings.username,
        use_https: settings.use_https,
        accept_invalid_certs: settings.accept_invalid_certs,
        minimize_to_tray: settings.minimize_to_tray,
        desktop_notifications: settings.desktop_notifications,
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
    let settings = ConnectionSettings {
        host: payload.host.trim().to_string(),
        username: payload.username.trim().to_string(),
        use_https: payload.use_https,
        accept_invalid_certs: payload.accept_invalid_certs,
        minimize_to_tray: payload.minimize_to_tray,
        desktop_notifications: payload.desktop_notifications,
    };

    store
        .save(&settings)
        .map_err(|e| format!("Einstellungen konnten nicht gespeichert werden: {e}"))?;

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
    client.get_internet_status().await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_throughput_sample(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<ThroughputSample, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    let sample = client
        .get_throughput_sample()
        .await
        .map_err(|e| e.to_string())?;

    let _ = state.throughput_store.record_sample(
        (sample.timestamp_ms / 1000) as i64,
        sample.downstream_bytes_per_sec,
        sample.upstream_bytes_per_sec,
    );

    Ok(sample)
}

#[tauri::command]
fn get_throughput_history(
    range: HistoryRange,
    state: State<'_, AppState>,
) -> Result<HistoryResponse, String> {
    state
        .throughput_store
        .query_history(range)
        .map_err(|e| format!("Durchsatz-Verlauf konnte nicht geladen werden: {e}"))
}

#[tauri::command]
async fn get_network_hosts(app: AppHandle) -> Result<Vec<NetworkHost>, String> {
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
async fn get_system_status(app: AppHandle) -> Result<SystemStatus, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.get_system_status().await.map_err(|e| e.to_string())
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
    let config = build_saved_config(&app)?;
    let client = AhaClient::new(config).map_err(|e| e.to_string())?;
    let sid = get_or_login_aha_sid(&client, &state).await?;

    match client.get_devices_with_sid(&sid).await {
        Ok(devices) => Ok(devices),
        Err(FritzError::AuthFailed(_)) => {
            // Session expired: refresh SID once and retry.
            let (new_sid, _) = client.login().await.map_err(|e| e.to_string())?;
            if let Ok(mut guard) = state.aha_sid.lock() {
                *guard = Some(new_sid.clone());
            }
            client
                .get_devices_with_sid(&new_sid)
                .await
                .map_err(|e| e.to_string())
        }
        Err(err) => Err(err.to_string()),
    }
}

#[tauri::command]
async fn set_smart_home_switch(
    app: AppHandle,
    state: State<'_, AppState>,
    ain: String,
    turn_on: bool,
) -> Result<bool, String> {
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
    let list = client.get_wlan_networks().await.map_err(|e| e.to_string())?;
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
    let list = client.get_wlan_networks().await.map_err(|e| e.to_string())?;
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
    app.autolaunch()
        .is_enabled()
        .map_err(|e| format!("Autostart-Status konnte nicht gelesen werden: {e}"))
}

#[tauri::command]
fn set_autostart_enabled(app: AppHandle, enabled: bool) -> Result<bool, String> {
    let manager = app.autolaunch();
    if enabled {
        manager
            .enable()
            .map_err(|e| format!("Autostart konnte nicht aktiviert werden: {e}"))?;
    } else {
        manager
            .disable()
            .map_err(|e| format!("Autostart konnte nicht deaktiviert werden: {e}"))?;
    }
    manager
        .is_enabled()
        .map_err(|e| format!("Autostart-Status konnte nicht geprüft werden: {e}"))
}

#[tauri::command]
async fn get_device_log(app: AppHandle) -> Result<Vec<DeviceLogEntry>, String> {
    let config = build_saved_config(&app)?;
    let client = Tr064Client::new(config).map_err(|e| e.to_string())?;
    client.get_device_log().await.map_err(|e| e.to_string())
}

#[tauri::command]
fn send_test_notification(app: AppHandle) -> Result<(), String> {
    app.notification()
        .builder()
        .title("FritzBoxApp")
        .body("Desktop-Benachrichtigungen sind aktiv.")
        .show()
        .map_err(|e| format!("Benachrichtigung konnte nicht gesendet werden: {e}"))
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open_item = MenuItem::with_id(app, "open", "FritzBoxApp öffnen", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Beenden", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open_item, &quit_item])?;

    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("FritzBoxApp")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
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

fn spawn_throughput_poller(app: AppHandle, store: Arc<ThroughputStore>) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(2));
        loop {
            interval.tick().await;
            let Ok(config) = build_saved_config(&app) else {
                continue;
            };
            if config.normalized_host().is_empty() {
                continue;
            }
            let Ok(client) = Tr064Client::new(config) else {
                continue;
            };
            if let Ok(sample) = client.get_throughput_sample().await {
                let _ = store.record_sample(
                    (sample.timestamp_ms / 1000) as i64,
                    sample.downstream_bytes_per_sec,
                    sample.upstream_bytes_per_sec,
                );
                let _ = app.emit("throughput-sample", sample);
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
                update_status(false, String::new(), Some("Keine FRITZ!Box konfiguriert.".into()));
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
                                        ev.caller.as_deref().unwrap_or("Unbekannte Rufnummer");
                                    let body = match ev.called.as_deref() {
                                        Some(called) => format!("Anruf von {caller} an {called}"),
                                        None => format!("Anruf von {caller}"),
                                    };
                                    let _ = app
                                        .notification()
                                        .builder()
                                        .title("Eingehender Anruf")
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
                        Some("CallMonitor-Verbindung getrennt. Verbinde neu...".into()),
                    );
                }
                Ok(Err(err)) => {
                    update_status(
                        false,
                        host,
                        Some(format!(
                            "Port 1012 nicht erreichbar ({err}). Falls noch nicht aktiv: #96*5* am Telefon wählen."
                        )),
                    );
                }
                Err(_) => {
                    update_status(
                        false,
                        host,
                        Some(
                            "Zeitüberschreitung bei Port 1012. Falls noch nicht aktiv: #96*5* am Telefon wählen."
                                .into(),
                        ),
                    );
                }
            }

            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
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
                .expect("App-Datenverzeichnis nicht verfügbar");
            let throughput_store = Arc::new(
                ThroughputStore::open(&app_data_dir)
                    .expect("SQLite-Datenbank konnte nicht geöffnet werden"),
            );
            let callmonitor_status = Arc::new(Mutex::new(CallMonitorStatus {
                connected: false,
                host: String::new(),
                last_error: None,
            }));

            app.manage(AppState {
                throughput_store: Arc::clone(&throughput_store),
                aha_sid: Mutex::new(None),
                callmonitor_status: Arc::clone(&callmonitor_status),
            });

            setup_tray(app.handle())?;
            spawn_throughput_poller(app.handle().clone(), throughput_store);
            spawn_callmonitor_listener(app.handle().clone(), callmonitor_status);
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
            get_internet_status,
            get_throughput_sample,
            get_throughput_history,
            get_network_hosts,
            wake_on_lan,
            get_system_status,
            get_smart_home_devices,
            set_smart_home_switch,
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
            get_device_log,
            send_test_notification,
        ])
        .run(tauri::generate_context!())
        .expect("Fehler beim Starten von FritzBoxApp");
}
