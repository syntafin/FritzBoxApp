use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fritz_store::{normalize_exe_key, AppFingerprintInput, ThroughputStore};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveAppActivity {
    pub exe_key: String,
    pub exe_path: String,
    pub app_name: String,
    pub company_name: Option<String>,
    pub file_version: Option<String>,
    pub product_version: Option<String>,
    pub down_bytes_per_sec: u64,
    pub up_bytes_per_sec: u64,
    pub active_connections: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppMonitorSnapshot {
    pub supported: bool,
    pub is_elevated: bool,
    pub etw_active: bool,
    pub etw_error: Option<String>,
    pub total_down_bytes_per_sec: u64,
    pub total_up_bytes_per_sec: u64,
    pub live_apps: Vec<LiveAppActivity>,
    pub timestamp_sec: i64,
}

pub struct AppMonitorState {
    pub is_elevated: bool,
    pub etw_active: AtomicBool,
    pub etw_error: Mutex<Option<String>>,
    pub snapshot: Mutex<AppMonitorSnapshot>,
}

impl AppMonitorState {
    pub fn new() -> Self {
        let is_elevated = is_process_elevated();
        Self {
            is_elevated,
            etw_active: AtomicBool::new(false),
            etw_error: Mutex::new(None),
            snapshot: Mutex::new(AppMonitorSnapshot {
                supported: cfg!(target_os = "windows"),
                is_elevated,
                etw_active: false,
                etw_error: None,
                total_down_bytes_per_sec: 0,
                total_up_bytes_per_sec: 0,
                live_apps: Vec::new(),
                timestamp_sec: now_sec(),
            }),
        }
    }

    pub fn current_snapshot(&self) -> AppMonitorSnapshot {
        self.snapshot
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|_| AppMonitorSnapshot {
                supported: cfg!(target_os = "windows"),
                is_elevated: self.is_elevated,
                etw_active: self.etw_active.load(Ordering::Relaxed),
                etw_error: None,
                total_down_bytes_per_sec: 0,
                total_up_bytes_per_sec: 0,
                live_apps: Vec::new(),
                timestamp_sec: now_sec(),
            })
    }
}

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn compute_sha256_file(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hex::encode(hasher.finalize()))
}

fn fallback_app_name(exe_path: &str) -> String {
    Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(exe_path)
        .to_string()
}

/// Static accumulator filled by the Windows ETW callback thread and drained every 2 seconds.
/// Maps `pid -> (down_bytes, up_bytes)`.
static ETW_BYTE_ACCUM: OnceLock<Mutex<HashMap<u32, (u64, u64)>>> = OnceLock::new();

fn etw_accum() -> &'static Mutex<HashMap<u32, (u64, u64)>> {
    ETW_BYTE_ACCUM.get_or_init(|| Mutex::new(HashMap::new()))
}

fn drain_etw_bytes() -> HashMap<u32, (u64, u64)> {
    match etw_accum().lock() {
        Ok(mut map) => std::mem::take(&mut *map),
        Err(_) => HashMap::new(),
    }
}

/// Starts the ETW kernel network session on a background OS thread (Windows only).
pub fn start_etw_thread(state: Arc<AppMonitorState>) {
    #[cfg(target_os = "windows")]
    {
        std::thread::Builder::new()
            .name("etw-net-monitor".into())
            .spawn(move || {
                win_impl::run_etw_session(state);
            })
            .ok();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = state;
    }
}

pub fn stop_etw_session() {
    #[cfg(target_os = "windows")]
    {
        win_impl::stop_etw_session_by_name();
    }
}

pub fn is_process_elevated() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_impl::is_elevated()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn restart_elevated() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::restart_as_admin()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Administrator restart is only supported on Windows.".into())
    }
}

pub fn is_elevated_autostart_enabled() -> bool {
    #[cfg(target_os = "windows")]
    {
        win_impl::is_elevated_autostart_enabled()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn enable_elevated_autostart() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::enable_elevated_autostart()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("Erhöhter Autostart wird nur unter Windows unterstützt.".into())
    }
}

pub fn disable_elevated_autostart() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        win_impl::disable_elevated_autostart()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(())
    }
}

/// Runs one polling tick (called every ~2 seconds):
/// - Collects active TCP/UDP connections per PID
/// - Drains ETW per-PID download/upload bytes
/// - Resolves executable paths, PE version info & SHA-256 (cached by file size + mtime)
/// - Persists per-app traffic & detects version/binary changes in SQLite
/// Returns newly detected `AppChangeEvent`s and the updated `AppMonitorSnapshot`.
pub struct MonitorPoller {
    pid_cache: HashMap<u32, (String, i64)>,
    meta_cache: HashMap<String, (u64, i64, AppFingerprintInput)>,
    last_tick_sec: i64,
}

impl MonitorPoller {
    pub fn new() -> Self {
        Self {
            pid_cache: HashMap::new(),
            meta_cache: HashMap::new(),
            last_tick_sec: now_sec(),
        }
    }

    pub fn tick(
        &mut self,
        state: &AppMonitorState,
        store: &ThroughputStore,
    ) -> (AppMonitorSnapshot, Vec<fritz_store::AppChangeEvent>) {
        let now = now_sec();
        let elapsed_secs = (now - self.last_tick_sec).max(1) as u64;
        self.last_tick_sec = now;

        #[cfg(not(target_os = "windows"))]
        {
            let _ = store;
            let snap = AppMonitorSnapshot {
                supported: false,
                is_elevated: false,
                etw_active: false,
                etw_error: Some(
                    "Application tracking is currently supported on Windows only.".into(),
                ),
                total_down_bytes_per_sec: 0,
                total_up_bytes_per_sec: 0,
                live_apps: Vec::new(),
                timestamp_sec: now,
            };
            if let Ok(mut guard) = state.snapshot.lock() {
                *guard = snap.clone();
            }
            return (snap, Vec::new());
        }

        #[cfg(target_os = "windows")]
        {
            let conn_counts = win_impl::collect_pid_connection_counts();
            let byte_deltas = drain_etw_bytes();

            // Union of all PIDs with either active connections or traffic bytes.
            let mut all_pids: HashMap<u32, (u32, u64, u64)> = HashMap::new();
            for (pid, count) in conn_counts {
                all_pids.entry(pid).or_insert((0, 0, 0)).0 = count;
            }
            for (pid, (down, up)) in byte_deltas {
                let entry = all_pids.entry(pid).or_insert((0, 0, 0));
                entry.1 = entry.1.saturating_add(down);
                entry.2 = entry.2.saturating_add(up);
            }

            // Expire stale PID cache entries older than 30 seconds.
            self.pid_cache.retain(|_, (_, seen)| now - *seen < 30);

            // Aggregate by normalized executable key (multiple PIDs like Chrome tabs share one app).
            struct AggApp {
                exe_path: String,
                connections: u32,
                down_bytes: u64,
                up_bytes: u64,
            }
            let mut by_exe: HashMap<String, AggApp> = HashMap::new();

            for (pid, (conns, down, up)) in all_pids {
                if pid == 0 {
                    continue;
                }
                let exe_path = if pid == 4 {
                    "System".to_string()
                } else if let Some((cached_path, seen)) = self.pid_cache.get_mut(&pid) {
                    *seen = now;
                    cached_path.clone()
                } else {
                    match win_impl::query_process_exe_path(pid) {
                        Some(p) => {
                            self.pid_cache.insert(pid, (p.clone(), now));
                            p
                        }
                        None => continue,
                    }
                };

                let key = normalize_exe_key(&exe_path);
                if key.is_empty() {
                    continue;
                }
                let agg = by_exe.entry(key).or_insert_with(|| AggApp {
                    exe_path: exe_path.clone(),
                    connections: 0,
                    down_bytes: 0,
                    up_bytes: 0,
                });
                agg.connections = agg.connections.saturating_add(conns);
                agg.down_bytes = agg.down_bytes.saturating_add(down);
                agg.up_bytes = agg.up_bytes.saturating_add(up);
            }

            let mut change_events = Vec::new();
            let mut traffic_batch: Vec<(String, u64, u64)> = Vec::new();
            let mut live_apps: Vec<LiveAppActivity> = Vec::new();
            let mut total_down_bps = 0u64;
            let mut total_up_bps = 0u64;

            for (exe_key, agg) in by_exe {
                let fp = self.resolve_fingerprint(
                    &exe_key,
                    &agg.exe_path,
                    now,
                    store,
                    &mut change_events,
                );

                if agg.down_bytes > 0 || agg.up_bytes > 0 {
                    traffic_batch.push((exe_key.clone(), agg.down_bytes, agg.up_bytes));
                }

                let down_bps = agg.down_bytes / elapsed_secs;
                let up_bps = agg.up_bytes / elapsed_secs;
                total_down_bps = total_down_bps.saturating_add(down_bps);
                total_up_bps = total_up_bps.saturating_add(up_bps);

                let (app_name, company_name, file_version, product_version) = match fp {
                    Some(info) => (
                        info.app_name,
                        info.company_name,
                        info.file_version,
                        info.product_version,
                    ),
                    None => (fallback_app_name(&agg.exe_path), None, None, None),
                };

                live_apps.push(LiveAppActivity {
                    exe_key,
                    exe_path: agg.exe_path,
                    app_name,
                    company_name,
                    file_version,
                    product_version,
                    down_bytes_per_sec: down_bps,
                    up_bytes_per_sec: up_bps,
                    active_connections: agg.connections,
                });
            }

            if !traffic_batch.is_empty() {
                let _ = store.record_app_traffic_batch(now, &traffic_batch);
            }

            live_apps.sort_by(|a, b| {
                let rate_a = a.down_bytes_per_sec + a.up_bytes_per_sec;
                let rate_b = b.down_bytes_per_sec + b.up_bytes_per_sec;
                rate_b
                    .cmp(&rate_a)
                    .then_with(|| b.active_connections.cmp(&a.active_connections))
                    .then_with(|| a.app_name.to_lowercase().cmp(&b.app_name.to_lowercase()))
            });

            let etw_active = state.etw_active.load(Ordering::Relaxed);
            let etw_error = state.etw_error.lock().ok().and_then(|g| g.clone());

            let snap = AppMonitorSnapshot {
                supported: true,
                is_elevated: state.is_elevated,
                etw_active,
                etw_error,
                total_down_bytes_per_sec: total_down_bps,
                total_up_bytes_per_sec: total_up_bps,
                live_apps,
                timestamp_sec: now,
            };

            if let Ok(mut guard) = state.snapshot.lock() {
                *guard = snap.clone();
            }

            (snap, change_events)
        }
    }

    #[cfg(target_os = "windows")]
    fn resolve_fingerprint(
        &mut self,
        exe_key: &str,
        exe_path: &str,
        now: i64,
        store: &ThroughputStore,
        change_events: &mut Vec<fritz_store::AppChangeEvent>,
    ) -> Option<AppFingerprintInput> {
        if exe_path.eq_ignore_ascii_case("System") {
            let sys_fp = AppFingerprintInput {
                exe_path: "System".into(),
                app_name: "Windows System (Kernel)".into(),
                company_name: Some("Microsoft Corporation".into()),
                file_description: Some("NT Kernel & System".into()),
                file_version: None,
                product_version: None,
                file_size: 0,
                modified_ts: 0,
                sha256: String::new(),
            };
            if !self.meta_cache.contains_key(exe_key) {
                let _ = store.upsert_app_fingerprint(now, &sys_fp);
                self.meta_cache
                    .insert(exe_key.to_string(), (0, 0, sys_fp.clone()));
            }
            return Some(sys_fp);
        }

        let path = Path::new(exe_path);
        let meta = std::fs::metadata(path).ok();
        let file_size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let modified_ts = meta
            .as_ref()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        if let Some((cached_size, cached_mtime, cached_fp)) = self.meta_cache.get(exe_key) {
            if *cached_size == file_size && *cached_mtime == modified_ts {
                return Some(cached_fp.clone());
            }
        }

        let ver = win_impl::read_pe_version_info(exe_path);
        let sha256 = compute_sha256_file(path).unwrap_or_default();
        let app_name = ver
            .product_name
            .clone()
            .or_else(|| ver.file_description.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| fallback_app_name(exe_path));

        let fp = AppFingerprintInput {
            exe_path: exe_path.to_string(),
            app_name,
            company_name: ver.company_name,
            file_description: ver.file_description,
            file_version: ver.file_version,
            product_version: ver.product_version,
            file_size,
            modified_ts,
            sha256,
        };

        if let Ok(Some(ev)) = store.upsert_app_fingerprint(now, &fp) {
            change_events.push(ev);
        }

        self.meta_cache
            .insert(exe_key.to_string(), (file_size, modified_ts, fp.clone()));

        Some(fp)
    }
}

pub fn poll_interval() -> Duration {
    Duration::from_secs(2)
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};

    use windows_sys::core::GUID;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_INSUFFICIENT_BUFFER,
        ERROR_SUCCESS, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6TABLE_OWNER_PID, MIB_TCPTABLE_OWNER_PID,
        MIB_UDP6TABLE_OWNER_PID, MIB_UDPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_ALL,
        UDP_TABLE_OWNER_PID,
    };
    use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO,
    };
    use windows_sys::Win32::System::Diagnostics::Etw::{
        CloseTrace, ControlTraceW, OpenTraceW, ProcessTrace, StartTraceW, CONTROLTRACE_HANDLE,
        EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_FLAG_NETWORK_TCPIP,
        EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE,
        EVENT_TRACE_SYSTEM_LOGGER_MODE, PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD,
        PROCESS_TRACE_MODE_REAL_TIME, WNODE_FLAG_TRACED_GUID,
    };
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken,
        QueryFullProcessImageNameW, WaitForSingleObject, INFINITE,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, ShellExecuteW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

    const SESSION_NAME: &str = "FritzBoxAppNetMonitor";
    const AUTOSTART_TASK_NAME: &str = "FritzBoxApp";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    // Microsoft-Windows-Kernel-Network / TcpIp MOF Event GUID:
    // {9A280AC0-C8E0-11D1-84E2-00C04FB998A2}
    const TCPIP_GUID: GUID = GUID {
        data1: 0x9a28_0ac0,
        data2: 0xc8e0,
        data3: 0x11d1,
        data4: [0x84, 0xe2, 0x00, 0xc0, 0x4f, 0xb9, 0x98, 0xa2],
    };

    // Microsoft-Windows-Kernel-Network / UdpIp MOF Event GUID:
    // {BF3A50C5-A9C9-4988-A005-2DF0B7C80F80}
    const UDPIP_GUID: GUID = GUID {
        data1: 0xbf3a_50c5,
        data2: 0xa9c9,
        data3: 0x4988,
        data4: [0xa0, 0x05, 0x2d, 0xf0, 0xb7, 0xc8, 0x0f, 0x80],
    };

    #[derive(Default)]
    pub struct PeVersionInfo {
        pub company_name: Option<String>,
        pub file_description: Option<String>,
        pub file_version: Option<String>,
        pub product_name: Option<String>,
        pub product_version: Option<String>,
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    fn guid_eq(a: &GUID, b: &GUID) -> bool {
        a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
    }

    pub fn is_elevated() -> bool {
        unsafe {
            let mut token: HANDLE = null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return false;
            }
            let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
            let mut return_len: u32 = 0;
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                &mut elevation as *mut _ as *mut _,
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut return_len,
            );
            CloseHandle(token);
            ok != 0 && elevation.TokenIsElevated != 0
        }
    }

    pub fn restart_as_admin() -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Could not determine the current executable path: {e}"))?;
        let exe_str = exe.to_string_lossy();
        let verb = to_wide_null("runas");
        let file = to_wide_null(&exe_str);
        let rc = unsafe {
            ShellExecuteW(
                null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
        };
        if rc <= 32 {
            return Err("Administrator launch was cancelled or blocked (UAC).".into());
        }
        Ok(())
    }

    fn run_schtasks_direct(args: &[&str]) -> std::io::Result<std::process::Output> {
        use std::os::windows::process::CommandExt;
        std::process::Command::new("schtasks.exe")
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    }

    fn run_schtasks_elevated(params: &str) -> Result<(), String> {
        let verb = to_wide_null("runas");
        let file = to_wide_null("schtasks.exe");
        let parameters = to_wide_null(params);
        let mut sei: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        sei.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS;
        sei.lpVerb = verb.as_ptr();
        sei.lpFile = file.as_ptr();
        sei.lpParameters = parameters.as_ptr();
        sei.nShow = SW_HIDE as i32;

        let ok = unsafe { ShellExecuteExW(&mut sei) };
        if ok == 0 {
            return Err(
                "Aufgabenplanung konnte nicht mit Administratorrechten aktualisiert werden (UAC abgebrochen)."
                    .into(),
            );
        }

        if !sei.hProcess.is_null() {
            let mut exit_code: u32 = 1;
            unsafe {
                WaitForSingleObject(sei.hProcess, INFINITE);
                GetExitCodeProcess(sei.hProcess, &mut exit_code);
                CloseHandle(sei.hProcess);
            }
            if exit_code != 0 {
                return Err(format!(
                    "Windows-Aufgabenplanung meldete Fehlercode {exit_code}."
                ));
            }
        }
        Ok(())
    }

    pub fn is_elevated_autostart_enabled() -> bool {
        run_schtasks_direct(&["/Query", "/TN", AUTOSTART_TASK_NAME])
            .map(|out| out.status.success())
            .unwrap_or(false)
    }

    pub fn enable_elevated_autostart() -> Result<(), String> {
        let exe = std::env::current_exe()
            .map_err(|e| format!("Eigener Programmpfad konnte nicht ermittelt werden: {e}"))?;
        let exe_str = exe.to_string_lossy();
        let tr_value = format!("\"{exe_str}\"");

        if is_elevated() {
            let out = run_schtasks_direct(&[
                "/Create",
                "/TN",
                AUTOSTART_TASK_NAME,
                "/TR",
                &tr_value,
                "/SC",
                "ONLOGON",
                "/RL",
                "HIGHEST",
                "/F",
            ])
            .map_err(|e| format!("schtasks.exe konnte nicht gestartet werden: {e}"))?;
            if out.status.success() {
                return Ok(());
            }
            let stderr = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "Erhöhter Autostart konnte nicht eingerichtet werden: {}",
                stderr.trim()
            ));
        }

        let escaped_exe = exe_str.replace('"', "\\\"");
        let params = format!(
            "/Create /TN \"{AUTOSTART_TASK_NAME}\" /TR \"\\\"{escaped_exe}\\\"\" /SC ONLOGON /RL HIGHEST /F"
        );
        run_schtasks_elevated(&params)
    }

    pub fn disable_elevated_autostart() -> Result<(), String> {
        if !is_elevated_autostart_enabled() {
            return Ok(());
        }

        if let Ok(out) = run_schtasks_direct(&["/Delete", "/TN", AUTOSTART_TASK_NAME, "/F"]) {
            if out.status.success() {
                return Ok(());
            }
        }

        let params = format!("/Delete /TN \"{AUTOSTART_TASK_NAME}\" /F");
        run_schtasks_elevated(&params)
    }

    pub fn query_process_exe_path(pid: u32) -> Option<String> {
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
            CloseHandle(handle);
            if ok == 0 || len == 0 {
                return None;
            }
            let s = String::from_utf16_lossy(&buf[..len as usize]);
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }

    pub fn read_pe_version_info(exe_path: &str) -> PeVersionInfo {
        let mut info = PeVersionInfo::default();
        let wide_path = to_wide_null(exe_path);

        unsafe {
            let mut dummy: u32 = 0;
            let size = GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut dummy);
            if size == 0 {
                return info;
            }

            let mut data = vec![0u8; size as usize];
            if GetFileVersionInfoW(wide_path.as_ptr(), 0, size, data.as_mut_ptr() as *mut _) == 0 {
                return info;
            }

            // Read VS_FIXEDFILEINFO as fallback for numeric FileVersion / ProductVersion.
            let root_sub = to_wide_null("\\");
            let mut fixed_ptr: *mut core::ffi::c_void = null_mut();
            let mut fixed_len: u32 = 0;
            let mut fixed_file_ver: Option<String> = None;
            let mut fixed_prod_ver: Option<String> = None;
            if VerQueryValueW(
                data.as_ptr() as *const _,
                root_sub.as_ptr(),
                &mut fixed_ptr,
                &mut fixed_len,
            ) != 0
                && !fixed_ptr.is_null()
                && (fixed_len as usize) >= std::mem::size_of::<VS_FIXEDFILEINFO>()
            {
                let fixed = &*(fixed_ptr as *const VS_FIXEDFILEINFO);
                let f1 = (fixed.dwFileVersionMS >> 16) & 0xFFFF;
                let f2 = fixed.dwFileVersionMS & 0xFFFF;
                let f3 = (fixed.dwFileVersionLS >> 16) & 0xFFFF;
                let f4 = fixed.dwFileVersionLS & 0xFFFF;
                if f1 != 0 || f2 != 0 || f3 != 0 || f4 != 0 {
                    fixed_file_ver = Some(format!("{f1}.{f2}.{f3}.{f4}"));
                }
                let p1 = (fixed.dwProductVersionMS >> 16) & 0xFFFF;
                let p2 = fixed.dwProductVersionMS & 0xFFFF;
                let p3 = (fixed.dwProductVersionLS >> 16) & 0xFFFF;
                let p4 = fixed.dwProductVersionLS & 0xFFFF;
                if p1 != 0 || p2 != 0 || p3 != 0 || p4 != 0 {
                    fixed_prod_ver = Some(format!("{p1}.{p2}.{p3}.{p4}"));
                }
            }

            // Read language/codepage pairs from \VarFileInfo\Translation.
            let mut codepages: Vec<(u16, u16)> = Vec::new();
            let trans_sub = to_wide_null("\\VarFileInfo\\Translation");
            let mut trans_ptr: *mut core::ffi::c_void = null_mut();
            let mut trans_len: u32 = 0;
            if VerQueryValueW(
                data.as_ptr() as *const _,
                trans_sub.as_ptr(),
                &mut trans_ptr,
                &mut trans_len,
            ) != 0
                && !trans_ptr.is_null()
                && trans_len >= 4
            {
                let count = (trans_len as usize) / 4;
                let pairs = std::slice::from_raw_parts(trans_ptr as *const u16, count * 2);
                for chunk in pairs.chunks_exact(2) {
                    codepages.push((chunk[0], chunk[1]));
                }
            }
            // Common fallbacks (en-US Unicode, de-DE Unicode, Neutral Unicode).
            for fallback in [(0x0409u16, 0x04B0u16), (0x0407, 0x04B0), (0x0000, 0x04B0)] {
                if !codepages.contains(&fallback) {
                    codepages.push(fallback);
                }
            }

            let query_str = |key: &str| -> Option<String> {
                for &(lang, cp) in &codepages {
                    let sub = to_wide_null(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\{key}"));
                    let mut val_ptr: *mut core::ffi::c_void = null_mut();
                    let mut val_len: u32 = 0;
                    if VerQueryValueW(
                        data.as_ptr() as *const _,
                        sub.as_ptr(),
                        &mut val_ptr,
                        &mut val_len,
                    ) != 0
                        && !val_ptr.is_null()
                        && val_len > 0
                    {
                        let slice =
                            std::slice::from_raw_parts(val_ptr as *const u16, val_len as usize);
                        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                        let s = String::from_utf16_lossy(&slice[..end]).trim().to_string();
                        if !s.is_empty() {
                            return Some(s);
                        }
                    }
                }
                None
            };

            info.company_name = query_str("CompanyName");
            info.file_description = query_str("FileDescription");
            info.product_name = query_str("ProductName");
            info.file_version = query_str("FileVersion").or(fixed_file_ver);
            info.product_version = query_str("ProductVersion").or(fixed_prod_ver);
        }

        info
    }

    pub fn collect_pid_connection_counts() -> HashMap<u32, u32> {
        let mut counts: HashMap<u32, u32> = HashMap::new();
        collect_tcp4(&mut counts);
        collect_tcp6(&mut counts);
        collect_udp4(&mut counts);
        collect_udp6(&mut counts);
        counts
    }

    fn collect_tcp4(counts: &mut HashMap<u32, u32>) {
        unsafe {
            let mut size: u32 = 0;
            let rc = GetExtendedTcpTable(
                null_mut(),
                &mut size,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            );
            if rc != ERROR_INSUFFICIENT_BUFFER || size == 0 {
                return;
            }
            let mut buf = vec![0u8; size as usize + 1024];
            let mut buf_len = buf.len() as u32;
            if GetExtendedTcpTable(
                buf.as_mut_ptr() as *mut _,
                &mut buf_len,
                0,
                AF_INET as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            ) == ERROR_SUCCESS
            {
                let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
                let num = table.dwNumEntries as usize;
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), num);
                for row in rows {
                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                }
            }
        }
    }

    fn collect_tcp6(counts: &mut HashMap<u32, u32>) {
        unsafe {
            let mut size: u32 = 0;
            let rc = GetExtendedTcpTable(
                null_mut(),
                &mut size,
                0,
                AF_INET6 as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            );
            if rc != ERROR_INSUFFICIENT_BUFFER || size == 0 {
                return;
            }
            let mut buf = vec![0u8; size as usize + 1024];
            let mut buf_len = buf.len() as u32;
            if GetExtendedTcpTable(
                buf.as_mut_ptr() as *mut _,
                &mut buf_len,
                0,
                AF_INET6 as u32,
                TCP_TABLE_OWNER_PID_ALL,
                0,
            ) == ERROR_SUCCESS
            {
                let table = &*(buf.as_ptr() as *const MIB_TCP6TABLE_OWNER_PID);
                let num = table.dwNumEntries as usize;
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), num);
                for row in rows {
                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                }
            }
        }
    }

    fn collect_udp4(counts: &mut HashMap<u32, u32>) {
        unsafe {
            let mut size: u32 = 0;
            let rc = GetExtendedUdpTable(
                null_mut(),
                &mut size,
                0,
                AF_INET as u32,
                UDP_TABLE_OWNER_PID,
                0,
            );
            if rc != ERROR_INSUFFICIENT_BUFFER || size == 0 {
                return;
            }
            let mut buf = vec![0u8; size as usize + 1024];
            let mut buf_len = buf.len() as u32;
            if GetExtendedUdpTable(
                buf.as_mut_ptr() as *mut _,
                &mut buf_len,
                0,
                AF_INET as u32,
                UDP_TABLE_OWNER_PID,
                0,
            ) == ERROR_SUCCESS
            {
                let table = &*(buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
                let num = table.dwNumEntries as usize;
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), num);
                for row in rows {
                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                }
            }
        }
    }

    fn collect_udp6(counts: &mut HashMap<u32, u32>) {
        unsafe {
            let mut size: u32 = 0;
            let rc = GetExtendedUdpTable(
                null_mut(),
                &mut size,
                0,
                AF_INET6 as u32,
                UDP_TABLE_OWNER_PID,
                0,
            );
            if rc != ERROR_INSUFFICIENT_BUFFER || size == 0 {
                return;
            }
            let mut buf = vec![0u8; size as usize + 1024];
            let mut buf_len = buf.len() as u32;
            if GetExtendedUdpTable(
                buf.as_mut_ptr() as *mut _,
                &mut buf_len,
                0,
                AF_INET6 as u32,
                UDP_TABLE_OWNER_PID,
                0,
            ) == ERROR_SUCCESS
            {
                let table = &*(buf.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID);
                let num = table.dwNumEntries as usize;
                let rows = std::slice::from_raw_parts(table.table.as_ptr(), num);
                for row in rows {
                    *counts.entry(row.dwOwningPid).or_insert(0) += 1;
                }
            }
        }
    }

    fn build_etw_properties_buffer() -> (Vec<u8>, Vec<u16>) {
        let name_wide = to_wide_null(SESSION_NAME);
        let props_size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
        let total_size = props_size + name_wide.len() * 2 + 64;
        let mut buf = vec![0u8; total_size];
        unsafe {
            let props = &mut *(buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES);
            props.Wnode.BufferSize = total_size as u32;
            props.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
            props.Wnode.ClientContext = 1; // QPC
            props.EnableFlags = EVENT_TRACE_FLAG_NETWORK_TCPIP;
            props.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_SYSTEM_LOGGER_MODE;
            props.LoggerNameOffset = props_size as u32;
        }
        (buf, name_wide)
    }

    pub fn stop_etw_session_by_name() {
        let (mut buf, name_wide) = build_etw_properties_buffer();
        unsafe {
            ControlTraceW(
                CONTROLTRACE_HANDLE { Value: 0 },
                name_wide.as_ptr(),
                buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
                EVENT_TRACE_CONTROL_STOP,
            );
        }
    }

    unsafe extern "system" fn etw_event_record_callback(record: *mut EVENT_RECORD) {
        if record.is_null() {
            return;
        }
        let rec = &*record;
        let provider = &rec.EventHeader.ProviderId;
        if !guid_eq(provider, &TCPIP_GUID) && !guid_eq(provider, &UDPIP_GUID) {
            return;
        }

        let opcode = rec.EventHeader.EventDescriptor.Opcode;
        let is_send = opcode == 10 || opcode == 26;
        let is_recv = opcode == 11 || opcode == 27;
        if !is_send && !is_recv {
            return;
        }

        if rec.UserData.is_null() || rec.UserDataLength < 8 {
            return;
        }

        let data =
            std::slice::from_raw_parts(rec.UserData as *const u8, rec.UserDataLength as usize);
        let pid = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
        let size = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as u64;
        if size == 0 {
            return;
        }

        if let Ok(mut map) = etw_accum().lock() {
            let entry = map.entry(pid).or_insert((0, 0));
            if is_recv {
                entry.0 = entry.0.saturating_add(size);
            } else {
                entry.1 = entry.1.saturating_add(size);
            }
        }
    }

    pub fn run_etw_session(state: Arc<AppMonitorState>) {
        // Stop any stale session left over from a previous crash.
        stop_etw_session_by_name();

        let (mut buf, mut name_wide) = build_etw_properties_buffer();
        let mut session_handle = CONTROLTRACE_HANDLE { Value: 0 };

        let start_rc = unsafe {
            StartTraceW(
                &mut session_handle,
                name_wide.as_ptr(),
                buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES,
            )
        };

        if start_rc != ERROR_SUCCESS && start_rc != ERROR_ALREADY_EXISTS {
            let msg = if start_rc == ERROR_ACCESS_DENIED {
                "Administrator privileges are required for per-app byte measurements (Windows ETW kernel networking)."
                    .to_string()
            } else {
                format!("Could not start ETW network session (Win32 code {start_rc}).")
            };
            state.etw_active.store(false, Ordering::Relaxed);
            if let Ok(mut guard) = state.etw_error.lock() {
                *guard = Some(msg);
            }
            return;
        }

        let mut logfile: EVENT_TRACE_LOGFILEW = unsafe { std::mem::zeroed() };
        logfile.LoggerName = name_wide.as_mut_ptr();
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(etw_event_record_callback);

        let trace_handle: PROCESSTRACE_HANDLE = unsafe { OpenTraceW(&mut logfile) };
        if trace_handle.Value == INVALID_HANDLE_VALUE as u64 || trace_handle.Value == u64::MAX {
            state.etw_active.store(false, Ordering::Relaxed);
            if let Ok(mut guard) = state.etw_error.lock() {
                *guard = Some("Could not open ETW trace stream.".into());
            }
            stop_etw_session_by_name();
            return;
        }

        state.etw_active.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = state.etw_error.lock() {
            *guard = None;
        }

        // Blocks until session is stopped (app exit).
        let mut handles = [trace_handle];
        unsafe {
            ProcessTrace(handles.as_mut_ptr(), 1, null(), null());
            CloseTrace(trace_handle);
        }

        state.etw_active.store(false, Ordering::Relaxed);
    }
}
