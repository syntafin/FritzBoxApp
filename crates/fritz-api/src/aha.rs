use std::time::Duration;

use md5::{Digest as _, Md5};
use pbkdf2::pbkdf2_hmac;
use reqwest::Method;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::Sha256;

use crate::error::{FritzError, Result};
use crate::response::{read_body_bytes, read_body_text};
use crate::FritzConfig;

const INVALID_SID: &str = "0000000000000000";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartHomeDevice {
    pub ain: String,
    pub name: String,
    pub product_name: String,
    pub manufacturer: String,
    pub present: bool,
    pub has_switch: bool,
    pub switch_on: Option<bool>,
    pub switch_locked: bool,
    pub temperature_celsius: Option<f32>,
    pub power_watts: Option<f32>,
    pub energy_kwh: Option<f32>,
    pub voltage_volts: Option<f32>,
    pub has_thermostat: bool,
    pub target_temp_celsius: Option<f32>,
    pub battery_percent: Option<u8>,
    pub battery_low: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsFilterSnapshot {
    pub settings: Value,
    pub domains: Vec<Value>,
}

pub struct AhaClient {
    config: FritzConfig,
    http: Client,
}

#[derive(Debug, Clone)]
struct SessionInfo {
    sid: String,
    challenge: String,
    block_time: u64,
}

impl AhaClient {
    pub fn new(config: FritzConfig) -> Result<Self> {
        if config.normalized_host().is_empty() {
            return Err(FritzError::InvalidConfig(
                "FRITZ!Box address cannot be empty.".into(),
            ));
        }

        let http = Client::builder()
            .timeout(Duration::from_secs(10))
            .danger_accept_invalid_certs(config.accept_invalid_certs)
            .build()?;

        Ok(Self { config, http })
    }

    /// Authenticates via `/login_sid.lua?version=2`, fetches Smart Home device count,
    /// and logs out cleanly so no stale session remains on the FRITZ!Box.
    pub async fn test_login_and_list(&self) -> Result<(String, usize)> {
        let (sid, auth_mode) = self.login().await?;

        let list_result = self.get_devices_with_sid(&sid).await;
        let _ = self.logout(&sid).await;

        let devices = list_result?;
        Ok((auth_mode, devices.len()))
    }

    pub async fn login(&self) -> Result<(String, String)> {
        let url = format!("{}/login_sid.lua?version=2", self.config.aha_base_url());
        let initial_xml = read_body_text(self.http.get(&url).send().await?).await?;
        let info = parse_session_info(&initial_xml)?;

        if info.block_time > 0 {
            return Err(FritzError::LoginBlocked(info.block_time));
        }

        if info.sid != INVALID_SID {
            return Ok((info.sid, "No sign-in required".into()));
        }

        if self.config.username.trim().is_empty() {
            return Err(FritzError::InvalidConfig(
                "A FRITZ!Box username is required to sign in on this router.".into(),
            ));
        }

        let (response_value, mode_label) =
            compute_challenge_response(&info.challenge, &self.config.password)?;

        let post_xml = self
            .http
            .post(&url)
            .form(&[
                ("username", self.config.username.as_str()),
                ("response", response_value.as_str()),
            ])
            .send()
            .await?;
        let post_xml = read_body_text(post_xml).await?;

        let auth_info = parse_session_info(&post_xml)?;
        if auth_info.sid == INVALID_SID {
            if auth_info.block_time > 0 {
                return Err(FritzError::LoginBlocked(auth_info.block_time));
            }
            return Err(FritzError::AuthFailed(
                "AHA sign-in was rejected (invalid credentials or missing Smart Home permission)."
                    .into(),
            ));
        }

        Ok((auth_info.sid, mode_label))
    }

    pub async fn logout(&self, sid: &str) -> Result<()> {
        let url = format!(
            "{}/login_sid.lua?version=2&logout=1&sid={sid}",
            self.config.aha_base_url()
        );
        let _ = self.http.get(&url).send().await?;
        Ok(())
    }

    /// Reads the FRITZ!OS DNS filter settings through its private web API.
    /// This API is not part of TR-064 and may change between FRITZ!OS releases.
    pub async fn get_dns_filter_with_sid(&self, sid: &str) -> Result<Value> {
        self.dns_filter_request_with_sid(sid, Method::GET, "", None)
            .await
    }

    pub async fn set_dns_filter_enabled_with_sid(&self, sid: &str, enabled: bool) -> Result<()> {
        self.dns_filter_request_with_sid(sid, Method::PUT, "", Some(json!({ "enabled": enabled })))
            .await?;
        Ok(())
    }

    pub async fn set_dns_filter_auto_update_with_sid(
        &self,
        sid: &str,
        enabled: bool,
        interval_seconds: u64,
    ) -> Result<()> {
        if ![0, 28_800, 86_400, 604_800, 2_592_000].contains(&interval_seconds) {
            return Err(FritzError::InvalidConfig(
                "Choose a supported DNS filter update interval.".into(),
            ));
        }
        self.dns_filter_request_with_sid(
            sid,
            Method::PUT,
            "",
            Some(json!({
                "automaticUpdate": {
                    "enabled": enabled,
                    "interval": interval_seconds,
                }
            })),
        )
        .await?;
        Ok(())
    }

    pub async fn get_dns_filter_domains_with_sid(&self, sid: &str) -> Result<Value> {
        self.dns_filter_request_with_sid(sid, Method::GET, "/domains", None)
            .await
    }

    pub async fn upsert_dns_filter_domain_with_sid(
        &self,
        sid: &str,
        domain: &str,
        action: &str,
        comment: &str,
    ) -> Result<()> {
        let domain = normalize_dns_domain(domain)?;
        if action != "allow" && action != "deny" {
            return Err(FritzError::InvalidConfig(
                "DNS domain action must be 'allow' or 'deny'.".into(),
            ));
        }
        let comment: String = comment.chars().take(100).collect();
        let domains = self.get_dns_filter_domains_with_sid(sid).await?;
        let existing = domains.as_array().and_then(|items| {
            items.iter().find(|item| {
                json_string_field(item, "domain")
                    .is_some_and(|value| value.eq_ignore_ascii_case(&domain))
            })
        });
        let entry = json!({
            "enabled": true,
            "action": action,
            "domain": domain,
            "comment": comment,
        });

        if let Some(item) = existing {
            let uid = json_string_field(item, "UID")
                .or_else(|| json_string_field(item, "uid"))
                .ok_or_else(|| FritzError::Xml("DNS domain entry has no UID.".into()))?;
            validate_dns_uid(&uid)?;
            self.dns_filter_request_with_sid(
                sid,
                Method::PUT,
                &format!("/domains/{uid}"),
                Some(entry),
            )
            .await?;
            return Ok(());
        }

        let created = self
            .dns_filter_request_with_sid(
                sid,
                Method::POST,
                "/domains",
                Some(json!({ "domain": domain, "action": action })),
            )
            .await?;
        let uid = created
            .get("newUids")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .and_then(|item| item.get("newUid"))
            .and_then(json_scalar_string)
            .ok_or_else(|| FritzError::Xml("FRITZ!Box did not return a DNS domain UID.".into()))?;
        validate_dns_uid(&uid)?;
        self.dns_filter_request_with_sid(sid, Method::PUT, &format!("/domains/{uid}"), Some(entry))
            .await?;
        Ok(())
    }

    pub async fn remove_dns_filter_domain_with_sid(&self, sid: &str, uid: &str) -> Result<()> {
        validate_dns_uid(uid)?;
        self.dns_filter_request_with_sid(sid, Method::DELETE, &format!("/domains/{uid}"), None)
            .await?;
        Ok(())
    }

    /// Creates a DNS filter list on the FRITZ!Box and returns its UID (e.g. `filterlist3`).
    /// The box starts fetching the list automatically after creation.
    pub async fn create_dns_filter_list_with_sid(
        &self,
        sid: &str,
        name: &str,
        url: &str,
    ) -> Result<String> {
        let name = normalize_dns_filter_name(name)?;
        let url = validate_dns_filter_url(url)?;
        let created = self
            .dns_filter_request_with_sid(
                sid,
                Method::POST,
                "/filterlists",
                Some(json!({ "name": name, "url": url })),
            )
            .await?;
        extract_dns_list_uid(&created)
    }

    /// Updates the name and source URL of an existing DNS filter list.
    pub async fn update_dns_filter_list_with_sid(
        &self,
        sid: &str,
        uid: &str,
        name: &str,
        url: &str,
    ) -> Result<()> {
        validate_dns_uid(uid)?;
        let name = normalize_dns_filter_name(name)?;
        let url = validate_dns_filter_url(url)?;
        self.dns_filter_request_with_sid(
            sid,
            Method::PUT,
            &format!("/filterlists/{uid}"),
            Some(json!({ "name": name, "url": url })),
        )
        .await?;
        Ok(())
    }

    /// Enables or disables a single DNS filter list.
    pub async fn set_dns_filter_list_enabled_with_sid(
        &self,
        sid: &str,
        uid: &str,
        enabled: bool,
    ) -> Result<()> {
        validate_dns_uid(uid)?;
        self.dns_filter_request_with_sid(
            sid,
            Method::PUT,
            &format!("/filterlists/{uid}"),
            Some(json!({ "enabled": enabled })),
        )
        .await?;
        Ok(())
    }

    /// Removes a DNS filter list from the FRITZ!Box.
    pub async fn remove_dns_filter_list_with_sid(&self, sid: &str, uid: &str) -> Result<()> {
        validate_dns_uid(uid)?;
        self.dns_filter_request_with_sid(sid, Method::DELETE, &format!("/filterlists/{uid}"), None)
            .await?;
        Ok(())
    }

    async fn dns_filter_request_with_sid(
        &self,
        sid: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value> {
        for api_prefix in ["api/v0/beta/dnsfilter", "api/v0/dnsfilter"] {
            let url = format!("{}/{api_prefix}{path}", self.config.aha_base_url());
            let mut request = self
                .http
                .request(method.clone(), &url)
                .header("Authorization", format!("AVM-SID {sid}"))
                .header("Cache-Control", "no-cache");
            if let Some(ref json_body) = body {
                request = request
                    .header("Content-Type", "application/json")
                    .body(json_body.to_string());
            }
            let response = request.send().await?;
            let status = response.status();
            let response_text = read_body_text(response).await?;

            if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                return Err(FritzError::AuthFailed(
                    "DNS filter access was denied. The FRITZ!Box user needs FRITZ!Box settings permission.".into(),
                ));
            }
            if status == StatusCode::NOT_FOUND {
                continue;
            }
            if status == StatusCode::BAD_REQUEST
                && serde_json::from_str::<Value>(&response_text)
                    .ok()
                    .and_then(|value| value.get("code").and_then(Value::as_i64))
                    == Some(3001)
            {
                return Err(FritzError::AuthFailed(
                    "The FRITZ!Box session expired. Refresh the DNS filter tab and try again."
                        .into(),
                ));
            }
            if !status.is_success() {
                return Err(FritzError::HttpStatus {
                    status: status.as_u16(),
                    body: "The FRITZ!Box rejected the DNS filter request.".into(),
                });
            }
            if response_text.trim().is_empty() {
                return Ok(Value::Null);
            }
            return serde_json::from_str(&response_text)
                .map_err(|error| FritzError::Xml(format!("Invalid DNS filter response: {error}")));
        }

        Err(FritzError::HttpStatus {
            status: StatusCode::NOT_FOUND.as_u16(),
            body: "This FRITZ!OS version does not expose the DNS filter API.".into(),
        })
    }

    /// Fetches all Smart Home devices using an existing valid SID.
    pub async fn get_devices_with_sid(&self, sid: &str) -> Result<Vec<SmartHomeDevice>> {
        let url = format!(
            "{}/webservices/homeautoswitch.lua?switchcmd=getdevicelistinfos&sid={sid}",
            self.config.aha_base_url()
        );
        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        let body = read_body_text(resp).await?;

        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "The AHA session expired or the account lacks permission.".into(),
            ));
        }

        if !status.is_success() {
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: body.chars().take(240).collect(),
            });
        }

        let mut devices = parse_device_list_infos(&body)?;
        devices.sort_by(|a, b| {
            b.present
                .cmp(&a.present)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        Ok(devices)
    }

    /// Switches a Smart Home actuator on or off and returns the resulting state (`true` = on).
    pub async fn set_switch_state_with_sid(
        &self,
        sid: &str,
        ain: &str,
        turn_on: bool,
    ) -> Result<bool> {
        let clean_ain: String = ain.chars().filter(|c| !c.is_whitespace()).collect();
        if clean_ain.is_empty() {
            return Err(FritzError::InvalidConfig("AIN cannot be empty.".into()));
        }

        let cmd = if turn_on {
            "setswitchon"
        } else {
            "setswitchoff"
        };
        let url = format!(
            "{}/webservices/homeautoswitch.lua?switchcmd={cmd}&ain={clean_ain}&sid={sid}",
            self.config.aha_base_url()
        );

        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        let body = read_body_text(resp).await?;

        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "The AHA session expired or the account lacks permission.".into(),
            ));
        }

        if !status.is_success() {
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: body.chars().take(240).collect(),
            });
        }

        match body.trim() {
            "1" => Ok(true),
            "0" => Ok(false),
            other => Err(FritzError::Xml(format!(
                "Unexpected response when switching the device: '{other}'"
            ))),
        }
    }

    /// Sets the target temperature on a DECT thermostat (`sethkrtsoll`).
    /// Valid range is 8.0–28.0 °C in 0.5 °C steps (values < 8.0 turn heating off = 253).
    pub async fn set_thermostat_target_with_sid(
        &self,
        sid: &str,
        ain: &str,
        temp_celsius: f32,
    ) -> Result<f32> {
        let clean_ain: String = ain.chars().filter(|c| !c.is_whitespace()).collect();
        if clean_ain.is_empty() {
            return Err(FritzError::InvalidConfig("AIN cannot be empty.".into()));
        }

        let (param, effective_temp) = if temp_celsius < 8.0 {
            (253u16, 0.0f32)
        } else {
            let clamped = temp_celsius.clamp(8.0, 28.0);
            let half_steps = (clamped * 2.0).round() as u16;
            (half_steps, half_steps as f32 / 2.0)
        };

        let url = format!(
            "{}/webservices/homeautoswitch.lua?switchcmd=sethkrtsoll&ain={clean_ain}&param={param}&sid={sid}",
            self.config.aha_base_url()
        );

        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        let body = read_body_text(resp).await?;

        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "The AHA session expired or the account lacks permission.".into(),
            ));
        }

        if !status.is_success() {
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: body.chars().take(240).collect(),
            });
        }

        Ok(effective_temp)
    }

    /// Downloads binary bytes (such as TAM voice messages) from a FRITZ!Box path using a valid SID.
    /// Modern FRITZ!OS hosts `/download.lua` on the TR-064 port (49000/49443); older versions
    /// serve it on the WebUI port (80/443). We try TR-064 first and fall back to WebUI.
    pub async fn download_bytes_with_sid(&self, sid: &str, path: &str) -> Result<Vec<u8>> {
        if let Ok(tr064) = crate::tr064::Tr064Client::new(self.config.clone()) {
            match tr064.get_tr064_bytes(path, Some(sid)).await {
                Ok(bytes) => return Ok(bytes),
                Err(FritzError::AuthFailed(msg)) => return Err(FritzError::AuthFailed(msg)),
                Err(_) => {
                    // Fall back to WebUI port (80/443) for older FRITZ!OS versions.
                }
            }
        }

        let trimmed = path.trim();
        let base = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else if trimmed.starts_with('/') {
            format!("{}{}", self.config.aha_base_url(), trimmed)
        } else {
            format!("{}/{}", self.config.aha_base_url(), trimmed)
        };

        let url = if base.contains("sid=") {
            base
        } else if base.contains('?') {
            format!("{base}&sid={sid}")
        } else {
            format!("{base}?sid={sid}")
        };

        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "The AHA session expired or the account lacks permission.".into(),
            ));
        }
        if !status.is_success() {
            let body = read_body_text(resp).await.unwrap_or_default();
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: body.chars().take(240).collect(),
            });
        }

        Ok(read_body_bytes(resp).await?)
    }
}

fn json_scalar_string(value: &Value) -> Option<String> {
    match value {
        Value::String(value) => Some(value.clone()),
        Value::Number(value) => Some(value.to_string()),
        _ => None,
    }
}

fn json_string_field(value: &Value, name: &str) -> Option<String> {
    value
        .as_object()?
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .and_then(|(_, value)| json_scalar_string(value))
}

fn validate_dns_uid(uid: &str) -> Result<()> {
    if uid.is_empty()
        || matches!(uid, "." | "..")
        || !uid
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    {
        return Err(FritzError::InvalidConfig("Invalid DNS domain UID.".into()));
    }
    Ok(())
}

fn normalize_dns_domain(input: &str) -> Result<String> {
    let domain = input.trim().trim_end_matches('.').to_ascii_lowercase();
    let valid = !domain.is_empty()
        && domain.len() <= 253
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
                && label
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric())
                && label
                    .chars()
                    .last()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric())
        });
    if !valid {
        return Err(FritzError::InvalidConfig(
            "Enter a valid domain name, such as example.com.".into(),
        ));
    }
    Ok(domain)
}

/// Extracts the UID of a newly created DNS filter list/domain from an
/// `{ "newUids": [ { "newUid": ... } ] }` response.
fn extract_dns_list_uid(value: &Value) -> Result<String> {
    let uid = value
        .get("newUids")
        .and_then(Value::as_array)
        .and_then(|items| items.first())
        .and_then(|item| item.get("newUid"))
        .and_then(json_scalar_string)
        .ok_or_else(|| {
            FritzError::Xml("FRITZ!Box did not return a UID for the new DNS filter entry.".into())
        })?;
    validate_dns_uid(&uid)?;
    Ok(uid)
}

fn normalize_dns_filter_name(input: &str) -> Result<String> {
    let name = input.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(FritzError::InvalidConfig(
            "Enter a list name of up to 120 characters.".into(),
        ));
    }
    Ok(name.into())
}

fn validate_dns_filter_url(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() || trimmed.len() > 500 {
        return Err(FritzError::InvalidConfig(
            "Enter a valid list URL of up to 500 characters.".into(),
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|_| FritzError::InvalidConfig(
        "Enter a complete list URL, such as https://example.com/blocklist.txt.".into(),
    ))?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
        return Err(FritzError::InvalidConfig(
            "The list URL must start with http:// or https:// and include a host name.".into(),
        ));
    }
    Ok(trimmed.into())
}

fn parse_device_list_infos(xml: &str) -> Result<Vec<SmartHomeDevice>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid AHA device list: {e}")))?;

    let mut devices = Vec::new();

    for node in doc.descendants().filter(|n| n.has_tag_name("device")) {
        let ain = node
            .attribute("identifier")
            .unwrap_or("")
            .trim()
            .to_string();
        if ain.is_empty() {
            continue;
        }
        let product_name = node
            .attribute("productname")
            .unwrap_or("Smart Home device")
            .trim()
            .to_string();
        let manufacturer = node
            .attribute("manufacturer")
            .unwrap_or("")
            .trim()
            .to_string();

        let child_text = |parent: roxmltree::Node<'_, '_>, tag: &str| -> Option<String> {
            parent
                .children()
                .find(|c| c.has_tag_name(tag))
                .and_then(|c| c.text())
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty())
        };

        let name = child_text(node, "name").unwrap_or_else(|| product_name.clone());
        let present = child_text(node, "present").as_deref() == Some("1");

        // Switch state (legacy <switch> or HAN-FUN <simpleonoff>)
        let (has_switch, switch_on, switch_locked) =
            if let Some(sw) = node.children().find(|c| c.has_tag_name("switch")) {
                let state = child_text(sw, "state").and_then(|s| match s.as_str() {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                });
                let locked = child_text(sw, "lock").as_deref() == Some("1");
                (true, state, locked)
            } else if let Some(simple) = node.children().find(|c| c.has_tag_name("simpleonoff")) {
                let state = child_text(simple, "state").and_then(|s| match s.as_str() {
                    "1" => Some(true),
                    "0" => Some(false),
                    _ => None,
                });
                (true, state, false)
            } else {
                (false, None, false)
            };

        // Temperature in 0.1 °C steps
        let temperature_celsius = node
            .children()
            .find(|c| c.has_tag_name("temperature"))
            .and_then(|t| child_text(t, "celsius"))
            .and_then(|v| v.parse::<i32>().ok())
            .map(|tenths| tenths as f32 / 10.0);

        // Powermeter: power in mW, energy in Wh, voltage in mV
        let (power_watts, energy_kwh, voltage_volts) =
            if let Some(pm) = node.children().find(|c| c.has_tag_name("powermeter")) {
                let power = child_text(pm, "power")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|mw| mw / 1000.0);
                let energy = child_text(pm, "energy")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|wh| wh / 1000.0);
                let voltage = child_text(pm, "voltage")
                    .and_then(|v| v.parse::<f32>().ok())
                    .map(|mv| mv / 1000.0);
                (power, energy, voltage)
            } else {
                (None, None, None)
            };

        // Thermostat target temperature (0.5 °C steps; 253 = off, 254 = on)
        let hkr_node = node.children().find(|c| c.has_tag_name("hkr"));
        let has_thermostat = hkr_node.is_some();
        let target_temp_celsius = hkr_node
            .and_then(|hkr| child_text(hkr, "tsoll"))
            .and_then(|v| v.parse::<u16>().ok())
            .filter(|&v| v >= 16 && v <= 56)
            .map(|half_deg| half_deg as f32 / 2.0);

        let battery_percent = child_text(node, "battery").and_then(|v| v.parse::<u8>().ok());
        let battery_low = child_text(node, "batterylow").as_deref() == Some("1");

        devices.push(SmartHomeDevice {
            ain,
            name,
            product_name,
            manufacturer,
            present,
            has_switch,
            switch_on,
            switch_locked,
            temperature_celsius,
            power_watts,
            energy_kwh,
            voltage_volts,
            has_thermostat,
            target_temp_celsius,
            battery_percent,
            battery_low,
        });
    }

    Ok(devices)
}

fn parse_session_info(xml: &str) -> Result<SessionInfo> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid SessionInfo XML: {e}")))?;

    let get = |tag: &str| -> String {
        doc.descendants()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .unwrap_or("")
            .trim()
            .to_string()
    };

    let sid = get("SID");
    let challenge = get("Challenge");
    let block_time = get("BlockTime").parse::<u64>().unwrap_or(0);

    if sid.is_empty() {
        return Err(FritzError::Xml(
            "SID is missing from the login_sid.lua response.".into(),
        ));
    }

    Ok(SessionInfo {
        sid,
        challenge,
        block_time,
    })
}

/// Computes the AVM challenge response for either PBKDF2 (`2$...`, FRITZ!OS >= 7.24)
/// or legacy MD5 challenges.
pub fn compute_challenge_response(challenge: &str, password: &str) -> Result<(String, String)> {
    if challenge.starts_with("2$") {
        let parts: Vec<&str> = challenge.split('$').collect();
        if parts.len() != 5 {
            return Err(FritzError::AuthFailed(format!(
                "Invalid PBKDF2 challenge format: {challenge}"
            )));
        }

        let iter1: u32 = parts[1]
            .parse()
            .map_err(|_| FritzError::AuthFailed("Invalid PBKDF2 iteration 1".into()))?;
        let salt1 = hex::decode(parts[2])
            .map_err(|_| FritzError::AuthFailed("Invalid PBKDF2 salt 1".into()))?;
        let iter2: u32 = parts[3]
            .parse()
            .map_err(|_| FritzError::AuthFailed("Invalid PBKDF2 iteration 2".into()))?;
        let salt2 = hex::decode(parts[4])
            .map_err(|_| FritzError::AuthFailed("Invalid PBKDF2 salt 2".into()))?;

        let mut hash1 = [0u8; 32];
        pbkdf2_hmac::<Sha256>(password.as_bytes(), &salt1, iter1, &mut hash1);

        let mut hash2 = [0u8; 32];
        pbkdf2_hmac::<Sha256>(&hash1, &salt2, iter2, &mut hash2);

        Ok((
            format!("{}${}", parts[4], hex::encode(hash2)),
            "PBKDF2 (FRITZ!OS v2)".into(),
        ))
    } else {
        // Legacy MD5: replace codepoints > 255 with '.' and encode as UTF-16LE.
        let combined = format!("{challenge}-{password}");
        let mut utf16le = Vec::with_capacity(combined.len() * 2);
        for ch in combined.chars() {
            let code = if (ch as u32) > 255 {
                '.' as u16
            } else {
                ch as u16
            };
            utf16le.extend_from_slice(&code.to_le_bytes());
        }

        let mut hasher = Md5::new();
        hasher.update(&utf16le);
        let digest = hex::encode(hasher.finalize());

        Ok((format!("{challenge}-{digest}"), "MD5 (Legacy)".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_avm_md5_reference_vector() {
        let (resp, mode) =
            compute_challenge_response("1234567z", "äbc").expect("md5 vector computes");
        assert_eq!(resp, "1234567z-9e224a41eeefa284df7bb0f26c2913e2");
        assert_eq!(mode, "MD5 (Legacy)");
    }

    #[test]
    fn computes_pbkdf2_v2_response_format() {
        let challenge = "2$10$01020304$10$0a0b0c0d";
        let (resp, mode) =
            compute_challenge_response(challenge, "testpass").expect("pbkdf2 computes");
        assert_eq!(mode, "PBKDF2 (FRITZ!OS v2)");
        let parts: Vec<&str> = resp.split('$').collect();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0], "0a0b0c0d");
        assert_eq!(parts[1].len(), 64);
    }

    #[test]
    fn parses_smart_home_device_list_infos() {
        let sample = r#"<devicelist version="1" fwversion="7.81">
          <device identifier="08761 0001234" id="16" productname="FRITZ!DECT 200" manufacturer="AVM">
            <present>1</present>
            <name>Schreibtisch</name>
            <switch>
              <state>1</state>
              <lock>0</lock>
            </switch>
            <powermeter>
              <voltage>231500</voltage>
              <power>42350</power>
              <energy>125430</energy>
            </powermeter>
            <temperature>
              <celsius>225</celsius>
            </temperature>
          </device>
        </devicelist>"#;

        let devices = parse_device_list_infos(sample).expect("parses devices");
        assert_eq!(devices.len(), 1);
        let d = &devices[0];
        assert_eq!(d.ain, "08761 0001234");
        assert_eq!(d.name, "Schreibtisch");
        assert!(d.present);
        assert!(d.has_switch);
        assert_eq!(d.switch_on, Some(true));
        assert_eq!(d.temperature_celsius, Some(22.5));
        assert!((d.power_watts.unwrap() - 42.35).abs() < 0.01);
        assert!((d.energy_kwh.unwrap() - 125.43).abs() < 0.01);
        assert!((d.voltage_volts.unwrap() - 231.5).abs() < 0.1);
    }

    #[test]
    fn validates_dns_filter_list_name_and_url() {
        assert_eq!(
            normalize_dns_filter_name("  AdBlock List  ").unwrap(),
            "AdBlock List"
        );
        assert!(normalize_dns_filter_name("   ").is_err());

        assert!(validate_dns_filter_url("https://example.com/list.txt").is_ok());
        assert!(validate_dns_filter_url("http://fritz.box/lists/hosts.conf").is_ok());
        assert!(validate_dns_filter_url("").is_err());
        assert!(validate_dns_filter_url("ftp://example.com/list.txt").is_err());
        assert!(validate_dns_filter_url("not a url at all!").is_err());
    }

    #[test]
    fn extracts_uid_from_new_uids_response() {
        let sample = json!({
            "newUids": [{ "newUid": "filterlist7", "path": "dnsfilter/filterlists" }]
        });
        assert_eq!(extract_dns_list_uid(&sample).unwrap(), "filterlist7");

        let empty = json!({});
        assert!(extract_dns_list_uid(&empty).is_err());
    }
}
