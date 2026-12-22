use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::history::{HistoryRange, ThroughputStore, HOUR_SECS};
use crate::Result;

#[derive(Debug, Clone)]
pub struct AppFingerprintInput {
    pub exe_path: String,
    pub app_name: String,
    pub company_name: Option<String>,
    pub file_description: Option<String>,
    pub file_version: Option<String>,
    pub product_version: Option<String>,
    pub file_size: u64,
    pub modified_ts: i64,
    pub sha256: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppFingerprint {
    pub exe_key: String,
    pub exe_path: String,
    pub app_name: String,
    pub company_name: Option<String>,
    pub file_description: Option<String>,
    pub file_version: Option<String>,
    pub product_version: Option<String>,
    pub file_size: u64,
    pub modified_ts: i64,
    pub sha256: String,
    pub first_seen_ts: i64,
    pub last_seen_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppChangeEvent {
    pub id: i64,
    pub detected_ts: i64,
    pub exe_key: String,
    pub exe_path: String,
    pub app_name: String,
    pub change_kind: String,
    pub summary: String,
    pub old_file_version: Option<String>,
    pub new_file_version: Option<String>,
    pub old_product_version: Option<String>,
    pub new_product_version: Option<String>,
    pub old_company: Option<String>,
    pub new_company: Option<String>,
    pub old_sha256: Option<String>,
    pub new_sha256: Option<String>,
    pub acknowledged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUsageEntry {
    pub exe_key: String,
    pub exe_path: String,
    pub app_name: String,
    pub company_name: Option<String>,
    pub file_version: Option<String>,
    pub product_version: Option<String>,
    pub down_bytes: u64,
    pub up_bytes: u64,
    pub total_bytes: u64,
    pub first_seen_ts: i64,
    pub last_seen_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUsageBucketPoint {
    pub timestamp_sec: i64,
    pub down_bytes: u64,
    pub up_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUsageResponse {
    pub range: HistoryRange,
    pub total_down_bytes: u64,
    pub total_up_bytes: u64,
    pub apps: Vec<AppUsageEntry>,
    pub timeline: Vec<AppUsageBucketPoint>,
}

pub fn normalize_exe_key(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

fn short_hash(hash: &str) -> &str {
    if hash.len() > 12 {
        &hash[..12]
    } else {
        hash
    }
}

fn now_sec() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl ThroughputStore {
    /// Upserts an application's PE version info & binary fingerprint.
    /// If the application was already known and its version, publisher, or SHA-256 changed,
    /// inserts and returns a new `AppChangeEvent`.
    pub fn upsert_app_fingerprint(
        &self,
        ts_sec: i64,
        input: &AppFingerprintInput,
    ) -> Result<Option<AppChangeEvent>> {
        let exe_key = normalize_exe_key(&input.exe_path);
        if exe_key.is_empty() {
            return Ok(None);
        }

        let conn = self.conn.lock().expect("sqlite mutex poisoned");

        let existing: Option<(
            Option<String>,
            Option<String>,
            Option<String>,
            Option<String>,
            i64,
            String,
        )> = conn
            .query_row(
                "SELECT company_name, file_description, file_version, product_version, file_size, sha256
                 FROM app_fingerprints WHERE exe_key = ?1",
                params![&exe_key],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                },
            )
            .optional()?;

        let change_event =
            if let Some((old_company, old_desc, old_file_ver, old_prod_ver, old_size, old_sha)) =
                existing
            {
                let version_changed =
                    old_file_ver != input.file_version || old_prod_ver != input.product_version;
                let metadata_changed =
                    old_company != input.company_name || old_desc != input.file_description;
                let binary_changed =
                    (!old_sha.is_empty() && !input.sha256.is_empty() && old_sha != input.sha256)
                        || (old_size != input.file_size as i64 && input.file_size > 0);

                conn.execute(
                    "UPDATE app_fingerprints
                 SET exe_path = ?2,
                     app_name = ?3,
                     company_name = ?4,
                     file_description = ?5,
                     file_version = ?6,
                     product_version = ?7,
                     file_size = ?8,
                     modified_ts = ?9,
                     sha256 = ?10,
                     last_seen_ts = ?11
                 WHERE exe_key = ?1",
                    params![
                        &exe_key,
                        &input.exe_path,
                        &input.app_name,
                        &input.company_name,
                        &input.file_description,
                        &input.file_version,
                        &input.product_version,
                        input.file_size as i64,
                        input.modified_ts,
                        &input.sha256,
                        ts_sec,
                    ],
                )?;

                if version_changed || metadata_changed || binary_changed {
                    let change_kind = if version_changed {
                        "version_changed"
                    } else if binary_changed {
                        "binary_changed"
                    } else {
                        "metadata_changed"
                    };

                    let mut parts: Vec<String> = Vec::new();
                    if old_file_ver != input.file_version {
                        parts.push(format!(
                            "Dateiversion: {} -> {}",
                            old_file_ver.as_deref().unwrap_or("–"),
                            input.file_version.as_deref().unwrap_or("–")
                        ));
                    }
                    if old_prod_ver != input.product_version
                        && input.product_version != input.file_version
                    {
                        parts.push(format!(
                            "Produktversion: {} -> {}",
                            old_prod_ver.as_deref().unwrap_or("–"),
                            input.product_version.as_deref().unwrap_or("–")
                        ));
                    }
                    if old_company != input.company_name {
                        parts.push(format!(
                            "Hersteller: {} -> {}",
                            old_company.as_deref().unwrap_or("–"),
                            input.company_name.as_deref().unwrap_or("–")
                        ));
                    }
                    if binary_changed
                        && !old_sha.is_empty()
                        && !input.sha256.is_empty()
                        && old_sha != input.sha256
                    {
                        parts.push(format!(
                            "SHA-256: {} -> {}",
                            short_hash(&old_sha),
                            short_hash(&input.sha256)
                        ));
                    }
                    let summary = if parts.is_empty() {
                        "File metadata changed.".to_string()
                    } else {
                        parts.join(" · ")
                    };

                    conn.execute(
                        "INSERT INTO app_change_events (
                        detected_ts, exe_key, exe_path, app_name, change_kind, summary,
                        old_file_version, new_file_version,
                        old_product_version, new_product_version,
                        old_company, new_company,
                        old_sha256, new_sha256,
                        acknowledged
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 0)",
                        params![
                            ts_sec,
                            &exe_key,
                            &input.exe_path,
                            &input.app_name,
                            change_kind,
                            &summary,
                            &old_file_ver,
                            &input.file_version,
                            &old_prod_ver,
                            &input.product_version,
                            &old_company,
                            &input.company_name,
                            if old_sha.is_empty() {
                                None
                            } else {
                                Some(old_sha.as_str())
                            },
                            if input.sha256.is_empty() {
                                None
                            } else {
                                Some(input.sha256.as_str())
                            },
                        ],
                    )?;

                    let id = conn.last_insert_rowid();
                    Some(AppChangeEvent {
                        id,
                        detected_ts: ts_sec,
                        exe_key,
                        exe_path: input.exe_path.clone(),
                        app_name: input.app_name.clone(),
                        change_kind: change_kind.to_string(),
                        summary,
                        old_file_version: old_file_ver,
                        new_file_version: input.file_version.clone(),
                        old_product_version: old_prod_ver,
                        new_product_version: input.product_version.clone(),
                        old_company,
                        new_company: input.company_name.clone(),
                        old_sha256: if old_sha.is_empty() {
                            None
                        } else {
                            Some(old_sha)
                        },
                        new_sha256: if input.sha256.is_empty() {
                            None
                        } else {
                            Some(input.sha256.clone())
                        },
                        acknowledged: false,
                    })
                } else {
                    None
                }
            } else {
                conn.execute(
                    "INSERT INTO app_fingerprints (
                    exe_key, exe_path, app_name, company_name, file_description,
                    file_version, product_version, file_size, modified_ts, sha256,
                    first_seen_ts, last_seen_ts
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
                    params![
                        &exe_key,
                        &input.exe_path,
                        &input.app_name,
                        &input.company_name,
                        &input.file_description,
                        &input.file_version,
                        &input.product_version,
                        input.file_size as i64,
                        input.modified_ts,
                        &input.sha256,
                        ts_sec,
                    ],
                )?;
                None
            };

        Ok(change_event)
    }

    /// Updates `last_seen_ts` and accumulates hourly down/up bytes for a batch of applications.
    pub fn record_app_traffic_batch(
        &self,
        ts_sec: i64,
        entries: &[(String, u64, u64)],
    ) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let bucket_ts = (ts_sec / HOUR_SECS) * HOUR_SECS;
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let tx = conn.unchecked_transaction()?;

        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO app_traffic_hourly (bucket_ts, exe_key, down_bytes, up_bytes)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(bucket_ts, exe_key) DO UPDATE SET
                     down_bytes = down_bytes + excluded.down_bytes,
                     up_bytes = up_bytes + excluded.up_bytes",
            )?;
            let mut touch = tx.prepare_cached(
                "UPDATE app_fingerprints SET last_seen_ts = MAX(last_seen_ts, ?2) WHERE exe_key = ?1",
            )?;

            for (exe_path_or_key, down, up) in entries {
                if *down == 0 && *up == 0 {
                    continue;
                }
                let exe_key = normalize_exe_key(exe_path_or_key);
                if exe_key.is_empty() {
                    continue;
                }
                stmt.execute(params![bucket_ts, &exe_key, *down as i64, *up as i64])?;
                let _ = touch.execute(params![&exe_key, ts_sec]);
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn query_app_usage(&self, range: HistoryRange) -> Result<AppUsageResponse> {
        self.query_app_usage_at(range, now_sec())
    }

    pub fn query_app_usage_at(&self, range: HistoryRange, now_ts: i64) -> Result<AppUsageResponse> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let start_sec = now_ts - range.window_secs();
        let bucket = range.volume_bucket_secs();

        let mut app_stmt = conn.prepare(
            "SELECT
                t.exe_key,
                COALESCE(f.exe_path, t.exe_key),
                COALESCE(f.app_name, t.exe_key),
                f.company_name,
                f.file_version,
                f.product_version,
                SUM(t.down_bytes) AS down_sum,
                SUM(t.up_bytes) AS up_sum,
                COALESCE(f.first_seen_ts, MIN(t.bucket_ts)),
                COALESCE(f.last_seen_ts, MAX(t.bucket_ts))
             FROM app_traffic_hourly t
             LEFT JOIN app_fingerprints f ON f.exe_key = t.exe_key
             WHERE t.bucket_ts >= ?1
             GROUP BY t.exe_key
             ORDER BY (down_sum + up_sum) DESC",
        )?;

        let apps = app_stmt
            .query_map(params![start_sec], |row| {
                let down = row.get::<_, i64>(6)?.max(0) as u64;
                let up = row.get::<_, i64>(7)?.max(0) as u64;
                Ok(AppUsageEntry {
                    exe_key: row.get(0)?,
                    exe_path: row.get(1)?,
                    app_name: row.get(2)?,
                    company_name: row.get(3)?,
                    file_version: row.get(4)?,
                    product_version: row.get(5)?,
                    down_bytes: down,
                    up_bytes: up,
                    total_bytes: down.saturating_add(up),
                    first_seen_ts: row.get(8)?,
                    last_seen_ts: row.get(9)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut total_down_bytes = 0u64;
        let mut total_up_bytes = 0u64;
        for app in &apps {
            total_down_bytes = total_down_bytes.saturating_add(app.down_bytes);
            total_up_bytes = total_up_bytes.saturating_add(app.up_bytes);
        }

        let mut time_stmt = conn.prepare(
            "SELECT
                (bucket_ts / ?1) * ?1 AS b,
                SUM(down_bytes),
                SUM(up_bytes)
             FROM app_traffic_hourly
             WHERE bucket_ts >= ?2
             GROUP BY b
             ORDER BY b ASC",
        )?;

        let timeline = time_stmt
            .query_map(params![bucket, start_sec], |row| {
                Ok(AppUsageBucketPoint {
                    timestamp_sec: row.get(0)?,
                    down_bytes: row.get::<_, i64>(1)?.max(0) as u64,
                    up_bytes: row.get::<_, i64>(2)?.max(0) as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(AppUsageResponse {
            range,
            total_down_bytes,
            total_up_bytes,
            apps,
            timeline,
        })
    }

    pub fn query_app_change_events(&self, limit: usize) -> Result<Vec<AppChangeEvent>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT
                id, detected_ts, exe_key, exe_path, app_name, change_kind, summary,
                old_file_version, new_file_version,
                old_product_version, new_product_version,
                old_company, new_company,
                old_sha256, new_sha256,
                acknowledged
             FROM app_change_events
             ORDER BY detected_ts DESC, id DESC
             LIMIT ?1",
        )?;

        let rows = stmt
            .query_map(params![limit.max(1) as i64], |row| {
                Ok(AppChangeEvent {
                    id: row.get(0)?,
                    detected_ts: row.get(1)?,
                    exe_key: row.get(2)?,
                    exe_path: row.get(3)?,
                    app_name: row.get(4)?,
                    change_kind: row.get(5)?,
                    summary: row.get(6)?,
                    old_file_version: row.get(7)?,
                    new_file_version: row.get(8)?,
                    old_product_version: row.get(9)?,
                    new_product_version: row.get(10)?,
                    old_company: row.get(11)?,
                    new_company: row.get(12)?,
                    old_sha256: row.get(13)?,
                    new_sha256: row.get(14)?,
                    acknowledged: row.get::<_, i64>(15)? != 0,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        Ok(rows)
    }

    pub fn acknowledge_app_change_event(&self, id: i64) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE app_change_events SET acknowledged = 1 WHERE id = ?1",
            params![id],
        )?;
        Ok(())
    }

    pub fn acknowledge_all_app_change_events(&self) -> Result<()> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        conn.execute(
            "UPDATE app_change_events SET acknowledged = 1 WHERE acknowledged = 0",
            [],
        )?;
        Ok(())
    }

    pub fn query_app_fingerprints(&self) -> Result<Vec<AppFingerprint>> {
        let conn = self.conn.lock().expect("sqlite mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT
                exe_key, exe_path, app_name, company_name, file_description,
                file_version, product_version, file_size, modified_ts, sha256,
                first_seen_ts, last_seen_ts
             FROM app_fingerprints
             ORDER BY last_seen_ts DESC",
        )?;

        let rows = stmt
            .query_map([], |row| {
                Ok(AppFingerprint {
                    exe_key: row.get(0)?,
                    exe_path: row.get(1)?,
                    app_name: row.get(2)?,
                    company_name: row.get(3)?,
                    file_description: row.get(4)?,
                    file_version: row.get(5)?,
                    product_version: row.get(6)?,
                    file_size: row.get::<_, i64>(7)?.max(0) as u64,
                    modified_ts: row.get(8)?,
                    sha256: row.get(9)?,
                    first_seen_ts: row.get(10)?,
                    last_seen_ts: row.get(11)?,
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
    fn tracks_app_traffic_and_version_changes() {
        let store = ThroughputStore::open_in_memory().expect("opens memory db");
        let base = 1_700_000_000i64;

        let fp1 = AppFingerprintInput {
            exe_path: r"C:\Program Files\Browser\browser.exe".into(),
            app_name: "Browser".into(),
            company_name: Some("Example Corp".into()),
            file_description: Some("Web Browser".into()),
            file_version: Some("130.0.1.0".into()),
            product_version: Some("130.0.1".into()),
            file_size: 4_200_000,
            modified_ts: base - 10_000,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        };

        // First sight should not generate a change event
        let ev1 = store.upsert_app_fingerprint(base - 3600, &fp1).unwrap();
        assert!(ev1.is_none());

        // Identical fingerprint should not generate a change event
        let ev2 = store.upsert_app_fingerprint(base - 1800, &fp1).unwrap();
        assert!(ev2.is_none());

        // Updated version & SHA-256 should emit a version_changed event
        let fp2 = AppFingerprintInput {
            file_version: Some("131.0.0.0".into()),
            product_version: Some("131.0.0".into()),
            file_size: 4_350_000,
            modified_ts: base - 60,
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(),
            ..fp1.clone()
        };
        let ev3 = store
            .upsert_app_fingerprint(base - 60, &fp2)
            .unwrap()
            .expect("expected change event");
        assert_eq!(ev3.change_kind, "version_changed");
        assert_eq!(ev3.old_file_version.as_deref(), Some("130.0.1.0"));
        assert_eq!(ev3.new_file_version.as_deref(), Some("131.0.0.0"));
        assert!(!ev3.acknowledged);

        // Record traffic across two hours
        store
            .record_app_traffic_batch(base - 3600, &[(fp1.exe_path.clone(), 1_500_000, 250_000)])
            .unwrap();
        store
            .record_app_traffic_batch(base - 60, &[(fp1.exe_path.clone(), 500_000, 100_000)])
            .unwrap();

        let usage = store.query_app_usage_at(HistoryRange::Day, base).unwrap();
        assert_eq!(usage.total_down_bytes, 2_000_000);
        assert_eq!(usage.total_up_bytes, 350_000);
        assert_eq!(usage.apps.len(), 1);
        assert_eq!(usage.apps[0].app_name, "Browser");
        assert_eq!(usage.apps[0].file_version.as_deref(), Some("131.0.0.0"));
        assert_eq!(usage.timeline.len(), 2);

        store.acknowledge_app_change_event(ev3.id).unwrap();
        let events = store.query_app_change_events(10).unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0].acknowledged);
    }
}
