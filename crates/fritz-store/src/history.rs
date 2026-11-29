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
}
