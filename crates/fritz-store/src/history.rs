use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::Result;

const RAW_RETENTION_SECS: i64 = 48 * 3600;
const HOUR_SECS: i64 = 3600;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum HistoryRange {
    Day,
    Week,
    Month,
    ThreeMonths,
    Year,
}

impl HistoryRange {
    fn window_secs(self) -> i64 {
        match self {
            HistoryRange::Day => 24 * 3600,
            HistoryRange::Week => 7 * 24 * 3600,
            HistoryRange::Month => 30 * 24 * 3600,
            HistoryRange::ThreeMonths => 90 * 24 * 3600,
            HistoryRange::Year => 365 * 24 * 3600,
        }
    }

    fn bucket_secs(self) -> i64 {
        match self {
            HistoryRange::Day => 15 * 60,        // 15-minute buckets (up to 96 points)
            HistoryRange::Week => 2 * 3600,      // 2-hour buckets (up to 84 points)
            HistoryRange::Month => 6 * 3600,     // 6-hour buckets (up to 120 points)
            HistoryRange::ThreeMonths => 86_400, // daily buckets (up to 90 points)
            HistoryRange::Year => 3 * 86_400,    // 3-day buckets (up to 122 points)
        }
    }

    fn volume_bucket_secs(self) -> i64 {
        match self {
            HistoryRange::Day => 3600,           // hourly bars (up to 24)
            HistoryRange::Week => 86_400,        // daily bars (up to 7)
            HistoryRange::Month => 86_400,       // daily bars (up to 30)
            HistoryRange::ThreeMonths => 3 * 86_400,
            HistoryRange::Year => 15 * 86_400,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumePoint {
    pub timestamp_sec: i64,
    pub down_bytes: u64,
    pub up_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeHistoryResponse {
    pub range: HistoryRange,
    pub points: Vec<VolumePoint>,
    pub total_down_bytes: u64,
    pub total_up_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct HostSnapshot {
    pub mac: String,
    pub name: String,
    pub ip_address: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DevicePresence {
    pub mac: String,
    pub name: String,
    pub ip_address: String,
    pub first_seen_ts: i64,
    pub last_seen_ts: i64,
    pub total_online_secs: u64,
    pub is_active: bool,
}

#[derive(Debug, Clone)]
pub struct SmartHomeSampleInput {
    pub ain: String,
    pub temp_c: Option<f32>,
    pub power_w: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartHomeHistoryPoint {
    pub timestamp_sec: i64,
    pub avg_temp_c: Option<f32>,
    pub avg_power_w: Option<f32>,
    pub max_power_w: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DslHistoryPoint {
    pub timestamp_sec: i64,
    pub down_curr_kbps: u64,
    pub up_curr_kbps: u64,
    pub down_snr_db: Option<f32>,
    pub up_snr_db: Option<f32>,
    pub crc_errors: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryPoint {
    pub timestamp_sec: i64,
    pub down_avg_bps: u64,
    pub down_max_bps: u64,
    pub up_avg_bps: u64,
    pub up_max_bps: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryResponse {
    pub range: HistoryRange,
    pub points: Vec<HistoryPoint>,
    pub avg_down_bps: u64,
    pub peak_down_bps: u64,
    pub avg_up_bps: u64,
    pub peak_up_bps: u64,
    pub total_samples: u64,
}

pub struct ThroughputStore {
    conn: Mutex<Connection>,
}

impl ThroughputStore {
    pub fn open(app_data_dir: &Path) -> Result<Self> {
        fs::create_dir_all(app_data_dir)?;
        let db_path = app_data_dir.join("fritzbox.db");
        let conn = Connection::open(db_path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init(conn)
    }

    fn init(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;

             CREATE TABLE IF NOT EXISTS throughput_raw (
                 ts_sec INTEGER PRIMARY KEY,
                 down_bps INTEGER NOT NULL,
                 up_bps INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS throughput_hourly (
                 bucket_ts INTEGER PRIMARY KEY,
                 sample_count INTEGER NOT NULL,
                 down_sum INTEGER NOT NULL,
                 down_max INTEGER NOT NULL,
                 up_sum INTEGER NOT NULL,
                 up_max INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS volume_hourly (
                 bucket_ts INTEGER PRIMARY KEY,
                 down_bytes INTEGER NOT NULL,
                 up_bytes INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS volume_counter_state (
                 id INTEGER PRIMARY KEY CHECK (id = 1),
                 last_ts INTEGER NOT NULL,
                 last_rx_total INTEGER NOT NULL,
                 last_tx_total INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS device_presence (
                 mac TEXT PRIMARY KEY,
                 name TEXT NOT NULL,
                 ip_address TEXT NOT NULL,
                 first_seen_ts INTEGER NOT NULL,
                 last_seen_ts INTEGER NOT NULL,
                 total_online_secs INTEGER NOT NULL,
                 last_active INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS smarthome_history (
                 ain TEXT NOT NULL,
                 ts_sec INTEGER NOT NULL,
                 temp_c REAL,
                 power_w REAL,
                 PRIMARY KEY (ain, ts_sec)
             );

             CREATE TABLE IF NOT EXISTS dsl_history (
                 ts_sec INTEGER PRIMARY KEY,
                 down_curr_kbps INTEGER NOT NULL,
                 up_curr_kbps INTEGER NOT NULL,
                 down_snr_db REAL,
                 up_snr_db REAL,
                 crc_errors INTEGER
             );",
        )?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    /// Records a single throughput measurement (bytes/sec) into raw and hourly rollup tables.
    pub fn record_sample(
        &self,
        ts_sec: i64,
        down_bytes_per_sec: u64,
        up_bytes_per_sec: u64,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let hour_bucket = (ts_sec / HOUR_SECS) * HOUR_SECS;
        let down = down_bytes_per_sec as i64;
        let up = up_bytes_per_sec as i64;

        conn.execute(
            "INSERT OR REPLACE INTO throughput_raw (ts_sec, down_bps, up_bps)
             VALUES (?1, ?2, ?3)",
            params![ts_sec, down, up],
        )?;

        conn.execute(
            "INSERT INTO throughput_hourly (bucket_ts, sample_count, down_sum, down_max, up_sum, up_max)
             VALUES (?1, 1, ?2, ?2, ?3, ?3)
             ON CONFLICT(bucket_ts) DO UPDATE SET
                 sample_count = sample_count + 1,
                 down_sum = down_sum + excluded.down_sum,
                 down_max = MAX(down_max, excluded.down_max),
                 up_sum = up_sum + excluded.up_sum,
                 up_max = MAX(up_max, excluded.up_max)",
            params![hour_bucket, down, up],
        )?;

        // Prune raw samples older than 48h occasionally (when ts_sec is divisible by 60).
        if ts_sec % 60 < 2 {
            let cutoff = ts_sec - RAW_RETENTION_SECS;
            conn.execute(
                "DELETE FROM throughput_raw WHERE ts_sec < ?1",
                params![cutoff],
            )?;
        }

        Ok(())
    }

    pub fn query_history(&self, range: HistoryRange) -> Result<HistoryResponse> {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.query_history_at(range, now_sec)
    }

    pub fn query_history_at(&self, range: HistoryRange, now_sec: i64) -> Result<HistoryResponse> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let start_sec = now_sec - range.window_secs();
        let bucket = range.bucket_secs();

        let (points, total_samples): (Vec<HistoryPoint>, u64) = if range == HistoryRange::Day {
            let mut stmt = conn.prepare(
                "SELECT
                    (ts_sec / ?1) * ?1 AS b,
                    COUNT(*) AS cnt,
                    CAST(AVG(down_bps) AS INTEGER) AS d_avg,
                    MAX(down_bps) AS d_max,
                    CAST(AVG(up_bps) AS INTEGER) AS u_avg,
                    MAX(up_bps) AS u_max
                 FROM throughput_raw
                 WHERE ts_sec >= ?2
                 GROUP BY b
                 ORDER BY b ASC",
            )?;

            let mut total = 0u64;
            let rows = stmt
                .query_map(params![bucket, start_sec], |row| {
                    let cnt: i64 = row.get(1)?;
                    Ok((
                        cnt as u64,
                        HistoryPoint {
                            timestamp_sec: row.get(0)?,
                            down_avg_bps: row.get::<_, i64>(2)?.max(0) as u64,
                            down_max_bps: row.get::<_, i64>(3)?.max(0) as u64,
                            up_avg_bps: row.get::<_, i64>(4)?.max(0) as u64,
                            up_max_bps: row.get::<_, i64>(5)?.max(0) as u64,
                        },
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            let mut pts = Vec::with_capacity(rows.len());
            for (cnt, pt) in rows {
                total += cnt;
                pts.push(pt);
            }
            (pts, total)
        } else {
            let mut stmt = conn.prepare(
                "SELECT
                    (bucket_ts / ?1) * ?1 AS b,
                    SUM(sample_count) AS cnt,
                    CAST(SUM(down_sum) / MAX(SUM(sample_count), 1) AS INTEGER) AS d_avg,
                    MAX(down_max) AS d_max,
                    CAST(SUM(up_sum) / MAX(SUM(sample_count), 1) AS INTEGER) AS u_avg,
                    MAX(up_max) AS u_max
                 FROM throughput_hourly
                 WHERE bucket_ts >= ?2
                 GROUP BY b
                 ORDER BY b ASC",
            )?;

            let mut total = 0u64;
            let rows = stmt
                .query_map(params![bucket, start_sec], |row| {
                    let cnt: i64 = row.get(1)?;
                    Ok((
                        cnt as u64,
                        HistoryPoint {
                            timestamp_sec: row.get(0)?,
                            down_avg_bps: row.get::<_, i64>(2)?.max(0) as u64,
                            down_max_bps: row.get::<_, i64>(3)?.max(0) as u64,
                            up_avg_bps: row.get::<_, i64>(4)?.max(0) as u64,
                            up_max_bps: row.get::<_, i64>(5)?.max(0) as u64,
                        },
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;

            let mut pts = Vec::with_capacity(rows.len());
            for (cnt, pt) in rows {
                total += cnt;
                pts.push(pt);
            }
            (pts, total)
        };

        let (avg_down_bps, peak_down_bps, avg_up_bps, peak_up_bps) = if points.is_empty() {
            (0, 0, 0, 0)
        } else {
            let count = points.len() as u64;
            let down_sum: u64 = points.iter().map(|p| p.down_avg_bps).sum();
            let up_sum: u64 = points.iter().map(|p| p.up_avg_bps).sum();
            let peak_down = points.iter().map(|p| p.down_max_bps).max().unwrap_or(0);
            let peak_up = points.iter().map(|p| p.up_max_bps).max().unwrap_or(0);
            (down_sum / count, peak_down, up_sum / count, peak_up)
        };

        Ok(HistoryResponse {
            range,
            points,
            avg_down_bps,
            peak_down_bps,
            avg_up_bps,
            peak_up_bps,
            total_samples,
        })
    }

    /// Tracks cumulative 64-bit FRITZ!Box WAN byte counters and stores hourly volume deltas.
    /// Automatically detects counter resets (e.g. router reboot or reconnect) and distributes
    /// multi-hour gaps evenly across spanned hours.
    pub fn record_volume_counters(
        &self,
        ts_sec: i64,
        total_rx_bytes: u64,
        total_tx_bytes: u64,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");

        let prev: Option<(i64, u64, u64)> = {
            let mut stmt = conn.prepare(
                "SELECT last_ts, last_rx_total, last_tx_total FROM volume_counter_state WHERE id = 1",
            )?;
            let mut rows = stmt.query([])?;
            if let Some(row) = rows.next()? {
                Some((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?.max(0) as u64,
                    row.get::<_, i64>(2)?.max(0) as u64,
                ))
            } else {
                None
            }
        };

        if let Some((last_ts, last_rx, last_tx)) = prev {
            let rx_delta = if total_rx_bytes >= last_rx {
                total_rx_bytes - last_rx
            } else {
                total_rx_bytes
            };
            let tx_delta = if total_tx_bytes >= last_tx {
                total_tx_bytes - last_tx
            } else {
                total_tx_bytes
            };

            if rx_delta > 0 || tx_delta > 0 {
                let prev_hour = (last_ts / HOUR_SECS) * HOUR_SECS;
                let cur_hour = (ts_sec / HOUR_SECS) * HOUR_SECS;
                let spanned_hours = if cur_hour > prev_hour {
                    ((cur_hour - prev_hour) / HOUR_SECS).min(720)
                } else {
                    1
                };

                if spanned_hours <= 1 {
                    conn.execute(
                        "INSERT INTO volume_hourly (bucket_ts, down_bytes, up_bytes)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(bucket_ts) DO UPDATE SET
                             down_bytes = down_bytes + excluded.down_bytes,
                             up_bytes = up_bytes + excluded.up_bytes",
                        params![cur_hour, rx_delta as i64, tx_delta as i64],
                    )?;
                } else {
                    let count = spanned_hours as u64;
                    let rx_per = rx_delta / count;
                    let tx_per = tx_delta / count;
                    let rx_rem = rx_delta % count;
                    let tx_rem = tx_delta % count;

                    for step in 1..=spanned_hours {
                        let bucket = cur_hour - (spanned_hours - step) * HOUR_SECS;
                        let is_last = step == spanned_hours;
                        let d_rx = rx_per + if is_last { rx_rem } else { 0 };
                        let d_tx = tx_per + if is_last { tx_rem } else { 0 };
                        conn.execute(
                            "INSERT INTO volume_hourly (bucket_ts, down_bytes, up_bytes)
                             VALUES (?1, ?2, ?3)
                             ON CONFLICT(bucket_ts) DO UPDATE SET
                                 down_bytes = down_bytes + excluded.down_bytes,
                                 up_bytes = up_bytes + excluded.up_bytes",
                            params![bucket, d_rx as i64, d_tx as i64],
                        )?;
                    }
                }
            }
        }

        conn.execute(
            "INSERT INTO volume_counter_state (id, last_ts, last_rx_total, last_tx_total)
             VALUES (1, ?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET
                 last_ts = excluded.last_ts,
                 last_rx_total = excluded.last_rx_total,
                 last_tx_total = excluded.last_tx_total",
            params![ts_sec, total_rx_bytes as i64, total_tx_bytes as i64],
        )?;

        Ok(())
    }

    pub fn query_volume_history(&self, range: HistoryRange) -> Result<VolumeHistoryResponse> {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.query_volume_history_at(range, now_sec)
    }

    pub fn query_volume_history_at(
        &self,
        range: HistoryRange,
        now_sec: i64,
    ) -> Result<VolumeHistoryResponse> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let start_sec = now_sec - range.window_secs();
        let bucket = range.volume_bucket_secs();

        let mut stmt = conn.prepare(
            "SELECT
                (bucket_ts / ?1) * ?1 AS b,
                SUM(down_bytes) AS d_sum,
                SUM(up_bytes) AS u_sum
             FROM volume_hourly
             WHERE bucket_ts >= ?2
             GROUP BY b
             ORDER BY b ASC",
        )?;

        let points = stmt
            .query_map(params![bucket, start_sec], |row| {
                Ok(VolumePoint {
                    timestamp_sec: row.get(0)?,
                    down_bytes: row.get::<_, i64>(1)?.max(0) as u64,
                    up_bytes: row.get::<_, i64>(2)?.max(0) as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let total_down_bytes: u64 = points.iter().map(|p| p.down_bytes).sum();
        let total_up_bytes: u64 = points.iter().map(|p| p.up_bytes).sum();

        Ok(VolumeHistoryResponse {
            range,
            points,
            total_down_bytes,
            total_up_bytes,
        })
    }

    /// Updates tracked device presence/online durations and returns any newly discovered active MACs
    /// (after the initial baseline snapshot).
    pub fn record_hosts_snapshot(
        &self,
        ts_sec: i64,
        hosts: &[HostSnapshot],
    ) -> Result<Vec<HostSnapshot>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let existing_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM device_presence", [], |r| r.get(0))?;
        let had_existing = existing_count > 0;

        let mut newly_discovered = Vec::new();

        for host in hosts {
            let mac = host.mac.trim().to_uppercase();
            if mac.is_empty() {
                continue;
            }

            let existing: Option<(i64, i64, i64)> = {
                let mut stmt = conn.prepare(
                    "SELECT last_seen_ts, total_online_secs, last_active FROM device_presence WHERE mac = ?1",
                )?;
                let mut rows = stmt.query(params![mac])?;
                if let Some(row) = rows.next()? {
                    Some((row.get(0)?, row.get(1)?, row.get(2)?))
                } else {
                    None
                }
            };

            let active_flag = if host.active { 1i64 } else { 0i64 };

            if let Some((last_seen_ts, total_online, last_active)) = existing {
                let add_secs = if host.active && last_active == 1 && ts_sec > last_seen_ts {
                    (ts_sec - last_seen_ts).min(300)
                } else {
                    0
                };
                let next_last_seen = if host.active { ts_sec } else { last_seen_ts };
                conn.execute(
                    "UPDATE device_presence
                     SET name = ?2, ip_address = ?3, last_seen_ts = ?4, total_online_secs = ?5, last_active = ?6
                     WHERE mac = ?1",
                    params![
                        mac,
                        host.name,
                        host.ip_address,
                        next_last_seen,
                        total_online + add_secs,
                        active_flag
                    ],
                )?;
            } else {
                conn.execute(
                    "INSERT INTO device_presence (mac, name, ip_address, first_seen_ts, last_seen_ts, total_online_secs, last_active)
                     VALUES (?1, ?2, ?3, ?4, ?4, 0, ?5)",
                    params![mac, host.name, host.ip_address, ts_sec, active_flag],
                )?;
                if had_existing && host.active {
                    newly_discovered.push(HostSnapshot {
                        mac,
                        name: host.name.clone(),
                        ip_address: host.ip_address.clone(),
                        active: true,
                    });
                }
            }
        }

        Ok(newly_discovered)
    }

    pub fn query_device_presence(&self) -> Result<Vec<DevicePresence>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT mac, name, ip_address, first_seen_ts, last_seen_ts, total_online_secs, last_active
             FROM device_presence
             ORDER BY last_active DESC, total_online_secs DESC",
        )?;

        let rows = stmt
            .query_map([], |row| {
                Ok(DevicePresence {
                    mac: row.get(0)?,
                    name: row.get(1)?,
                    ip_address: row.get(2)?,
                    first_seen_ts: row.get(3)?,
                    last_seen_ts: row.get(4)?,
                    total_online_secs: row.get::<_, i64>(5)?.max(0) as u64,
                    is_active: row.get::<_, i64>(6)? == 1,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    pub fn record_smarthome_samples(
        &self,
        ts_sec: i64,
        samples: &[SmartHomeSampleInput],
    ) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        for s in samples {
            if s.ain.trim().is_empty() || (s.temp_c.is_none() && s.power_w.is_none()) {
                continue;
            }
            conn.execute(
                "INSERT OR REPLACE INTO smarthome_history (ain, ts_sec, temp_c, power_w)
                 VALUES (?1, ?2, ?3, ?4)",
                params![s.ain.trim(), ts_sec, s.temp_c, s.power_w],
            )?;
        }
        Ok(())
    }

    pub fn query_smarthome_history(
        &self,
        ain: &str,
        range: HistoryRange,
    ) -> Result<Vec<SmartHomeHistoryPoint>> {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        self.query_smarthome_history_at(ain, range, now_sec)
    }

    pub fn query_smarthome_history_at(
        &self,
        ain: &str,
        range: HistoryRange,
        now_sec: i64,
    ) -> Result<Vec<SmartHomeHistoryPoint>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let start_sec = now_sec - range.window_secs();
        let bucket = range.bucket_secs();

        let mut stmt = conn.prepare(
            "SELECT
                (ts_sec / ?1) * ?1 AS b,
                AVG(temp_c),
                AVG(power_w),
                MAX(power_w)
             FROM smarthome_history
             WHERE ain = ?2 AND ts_sec >= ?3
             GROUP BY b
             ORDER BY b ASC",
        )?;

        let rows = stmt
            .query_map(params![bucket, ain.trim(), start_sec], |row| {
                Ok(SmartHomeHistoryPoint {
                    timestamp_sec: row.get(0)?,
                    avg_temp_c: row.get::<_, Option<f64>>(1)?.map(|v| v as f32),
                    avg_power_w: row.get::<_, Option<f64>>(2)?.map(|v| v as f32),
                    max_power_w: row.get::<_, Option<f64>>(3)?.map(|v| v as f32),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    pub fn record_dsl_sample(
        &self,
        ts_sec: i64,
        down_curr_kbps: u64,
        up_curr_kbps: u64,
        down_snr_db: Option<f32>,
        up_snr_db: Option<f32>,
        crc_errors: Option<u64>,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "INSERT OR REPLACE INTO dsl_history
             (ts_sec, down_curr_kbps, up_curr_kbps, down_snr_db, up_snr_db, crc_errors)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                ts_sec,
                down_curr_kbps as i64,
                up_curr_kbps as i64,
                down_snr_db,
                up_snr_db,
                crc_errors.map(|v| v as i64),
            ],
        )?;
        Ok(())
    }

    pub fn query_dsl_history(&self, range: HistoryRange) -> Result<Vec<DslHistoryPoint>> {
        let now_sec = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let start_sec = now_sec - range.window_secs();
        let bucket = range.bucket_secs();

        let mut stmt = conn.prepare(
            "SELECT
                (ts_sec / ?1) * ?1 AS b,
                CAST(AVG(down_curr_kbps) AS INTEGER),
                CAST(AVG(up_curr_kbps) AS INTEGER),
                AVG(down_snr_db),
                AVG(up_snr_db),
                MAX(crc_errors)
             FROM dsl_history
             WHERE ts_sec >= ?2
             GROUP BY b
             ORDER BY b ASC",
        )?;

        let rows = stmt
            .query_map(params![bucket, start_sec], |row| {
                Ok(DslHistoryPoint {
                    timestamp_sec: row.get(0)?,
                    down_curr_kbps: row.get::<_, i64>(1)?.max(0) as u64,
                    up_curr_kbps: row.get::<_, i64>(2)?.max(0) as u64,
                    down_snr_db: row.get::<_, Option<f64>>(3)?.map(|v| v as f32),
                    up_snr_db: row.get::<_, Option<f64>>(4)?.map(|v| v as f32),
                    crc_errors: row.get::<_, Option<i64>>(5)?.map(|v| v.max(0) as u64),
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_queries_day_and_week_history() {
        let store = ThroughputStore::open_in_memory().expect("opens memory db");
        let base = 1_700_000_000i64;

        store.record_sample(base - 3600, 1_000_000, 200_000).unwrap();
        store.record_sample(base - 3500, 3_000_000, 400_000).unwrap();
        store.record_sample(base - 60, 2_000_000, 300_000).unwrap();

        let day = store.query_history_at(HistoryRange::Day, base).unwrap();
        assert_eq!(day.total_samples, 3);
        assert_eq!(day.peak_down_bps, 3_000_000);
        assert_eq!(day.peak_up_bps, 400_000);
        assert!(!day.points.is_empty());

        let week = store.query_history_at(HistoryRange::Week, base).unwrap();
        assert_eq!(week.total_samples, 3);
        assert_eq!(week.peak_down_bps, 3_000_000);

        let year = store.query_history_at(HistoryRange::Year, base).unwrap();
        assert_eq!(year.total_samples, 3);
    }

    #[test]
    fn tracks_volume_deltas_and_counter_resets() {
        let store = ThroughputStore::open_in_memory().expect("opens memory db");
        let base = 1_700_000_000i64;

        // First observation initializes baseline (no delta yet)
        store.record_volume_counters(base - 3600, 10_000, 2_000).unwrap();
        // Normal increment (+5000 down, +1000 up)
        store.record_volume_counters(base - 3500, 15_000, 3_000).unwrap();
        // Router reboot / counter reset (new counter 4000 down, 500 up)
        store.record_volume_counters(base - 60, 4_000, 500).unwrap();

        let day = store.query_volume_history_at(HistoryRange::Day, base).unwrap();
        assert_eq!(day.total_down_bytes, 9_000);
        assert_eq!(day.total_up_bytes, 1_500);
        assert!(!day.points.is_empty());
    }

    #[test]
    fn tracks_device_presence_and_detects_new_devices() {
        let store = ThroughputStore::open_in_memory().expect("opens memory db");
        let base = 1_700_000_000i64;

        let initial = vec![HostSnapshot {
            mac: "AA:BB:CC:DD:EE:FF".into(),
            name: "PC".into(),
            ip_address: "192.168.178.20".into(),
            active: true,
        }];
        // Baseline snapshot should not alert
        let alerts1 = store.record_hosts_snapshot(base, &initial).unwrap();
        assert!(alerts1.is_empty());

        // 60 seconds later: PC still active (+60s), plus a new phone appears
        let second = vec![
            initial[0].clone(),
            HostSnapshot {
                mac: "11:22:33:44:55:66".into(),
                name: "Gast-Handy".into(),
                ip_address: "192.168.178.99".into(),
                active: true,
            },
        ];
        let alerts2 = store.record_hosts_snapshot(base + 60, &second).unwrap();
        assert_eq!(alerts2.len(), 1);
        assert_eq!(alerts2[0].name, "Gast-Handy");

        let presence = store.query_device_presence().unwrap();
        assert_eq!(presence.len(), 2);
        let pc = presence.iter().find(|p| p.mac == "AA:BB:CC:DD:EE:FF").unwrap();
        assert_eq!(pc.total_online_secs, 60);
    }
}
