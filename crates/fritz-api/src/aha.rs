use std::time::Duration;

use md5::{Digest as _, Md5};
use pbkdf2::pbkdf2_hmac;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::error::{FritzError, Result};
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
                "FRITZ!Box-Adresse darf nicht leer sein.".into(),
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
        let initial_xml = self.http.get(&url).send().await?.text().await?;
        let info = parse_session_info(&initial_xml)?;

        if info.block_time > 0 {
            return Err(FritzError::LoginBlocked(info.block_time));
        }

        if info.sid != INVALID_SID {
            return Ok((info.sid, "Keine Anmeldung erforderlich".into()));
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
            .await?
            .text()
            .await?;

        let auth_info = parse_session_info(&post_xml)?;
        if auth_info.sid == INVALID_SID {
            if auth_info.block_time > 0 {
                return Err(FritzError::LoginBlocked(auth_info.block_time));
            }
            return Err(FritzError::AuthFailed(
                "AHA-Login abgelehnt (ungültige Zugangsdaten oder fehlende Smart-Home-Berechtigung)."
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

    /// Fetches all Smart Home devices using an existing valid SID.
    pub async fn get_devices_with_sid(&self, sid: &str) -> Result<Vec<SmartHomeDevice>> {
        let url = format!(
            "{}/webservices/homeautoswitch.lua?switchcmd=getdevicelistinfos&sid={sid}",
            self.config.aha_base_url()
        );
        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        let body = resp.text().await?;

        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "AHA-Sitzung abgelaufen oder fehlende Berechtigung.".into(),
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
            return Err(FritzError::InvalidConfig("AIN darf nicht leer sein.".into()));
        }

        let cmd = if turn_on { "setswitchon" } else { "setswitchoff" };
        let url = format!(
            "{}/webservices/homeautoswitch.lua?switchcmd={cmd}&ain={clean_ain}&sid={sid}",
            self.config.aha_base_url()
        );

        let resp = self.http.get(&url).send().await?;
        let status = resp.status();
        let body = resp.text().await?;

        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "AHA-Sitzung abgelaufen oder fehlende Berechtigung.".into(),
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
                "Unerwartete Antwort beim Schalten: '{other}'"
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
            return Err(FritzError::InvalidConfig("AIN darf nicht leer sein.".into()));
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
        let body = resp.text().await?;

        if status == StatusCode::FORBIDDEN || status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "AHA-Sitzung abgelaufen oder fehlende Berechtigung.".into(),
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
                "AHA-Sitzung abgelaufen oder fehlende Berechtigung.".into(),
            ));
        }
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: body.chars().take(240).collect(),
            });
        }

        Ok(resp.bytes().await?.to_vec())
    }
}

fn parse_device_list_infos(xml: &str) -> Result<Vec<SmartHomeDevice>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("AHA-Geräteliste ungültig: {e}")))?;

    let mut devices = Vec::new();

    for node in doc.descendants().filter(|n| n.has_tag_name("device")) {
        let ain = node.attribute("identifier").unwrap_or("").trim().to_string();
        if ain.is_empty() {
            continue;
        }
        let product_name = node
            .attribute("productname")
            .unwrap_or("Smart-Home-Gerät")
            .trim()
            .to_string();
        let manufacturer = node.attribute("manufacturer").unwrap_or("").trim().to_string();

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
        .map_err(|e| FritzError::Xml(format!("SessionInfo-XML ungültig: {e}")))?;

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
            "SID fehlt in der Antwort von login_sid.lua.".into(),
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
                "Ungültiges PBKDF2-Challenge-Format: {challenge}"
            )));
        }

        let iter1: u32 = parts[1]
            .parse()
            .map_err(|_| FritzError::AuthFailed("Ungültige PBKDF2-Iteration 1".into()))?;
        let salt1 = hex::decode(parts[2])
            .map_err(|_| FritzError::AuthFailed("Ungültiger PBKDF2-Salt 1".into()))?;
        let iter2: u32 = parts[3]
            .parse()
            .map_err(|_| FritzError::AuthFailed("Ungültige PBKDF2-Iteration 2".into()))?;
        let salt2 = hex::decode(parts[4])
            .map_err(|_| FritzError::AuthFailed("Ungültiger PBKDF2-Salt 2".into()))?;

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
            let code = if (ch as u32) > 255 { '.' as u16 } else { ch as u16 };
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
}
