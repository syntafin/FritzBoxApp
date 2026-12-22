use std::time::Duration;

use reqwest::header::{AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE};
use reqwest::{Client, StatusCode};

use crate::digest::DigestChallenge;
use crate::error::{FritzError, Result};
use crate::response::{read_body_bytes, read_body_text};
use crate::{DeviceInfo, FritzConfig};

pub struct Tr064Client {
    config: FritzConfig,
    http: Client,
}

impl Tr064Client {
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

    /// Calls `urn:dslforum-org:service:DeviceInfo:1#GetInfo` to verify TR-064 access.
    pub async fn get_device_info(&self) -> Result<DeviceInfo> {
        let xml = self
            .soap_call(
                "/upnp/control/deviceinfo",
                "urn:dslforum-org:service:DeviceInfo:1",
                "GetInfo",
                "",
            )
            .await?;

        parse_device_info(&xml)
    }

    /// Reboots the FRITZ!Box through `DeviceConfig:1#Reboot`.
    /// This action requires the FRITZ!Box user's configuration permission.
    pub async fn reboot_router(&self) -> Result<()> {
        self.soap_call(
            "/upnp/control/deviceconfig",
            "urn:dslforum-org:service:DeviceConfig:1",
            "Reboot",
            "",
        )
        .await?;
        Ok(())
    }

    pub async fn soap_call(
        &self,
        control_path: &str,
        service_type: &str,
        action: &str,
        arguments_xml: &str,
    ) -> Result<String> {
        let url = format!("{}{}", self.config.tr064_base_url(), control_path);
        let soap_action = format!("\"{service_type}#{action}\"");
        let body = format!(
            r#"<?xml version="1.0" encoding="utf-8"?>
<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/">
  <s:Body>
    <u:{action} xmlns:u="{service_type}">{arguments_xml}</u:{action}>
  </s:Body>
</s:Envelope>"#
        );

        let initial = self
            .http
            .post(&url)
            .header(CONTENT_TYPE, "text/xml; charset=\"utf-8\"")
            .header("SoapAction", &soap_action)
            .body(body.clone())
            .send()
            .await?;

        let response = if initial.status() == StatusCode::UNAUTHORIZED {
            let www_auth = initial
                .headers()
                .get(WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FritzError::AuthFailed(
                        "401 Unauthorized without a WWW-Authenticate header.".into(),
                    )
                })?;

            let challenge = DigestChallenge::parse(www_auth)?;
            let cnonce = format!("{:016x}", simple_cnonce());
            let auth_header = challenge.authorization_header(
                &self.config.username,
                &self.config.password,
                "POST",
                control_path,
                &cnonce,
                1,
            )?;

            self.http
                .post(&url)
                .header(CONTENT_TYPE, "text/xml; charset=\"utf-8\"")
                .header("SoapAction", &soap_action)
                .header(AUTHORIZATION, auth_header)
                .body(body)
                .send()
                .await?
        } else {
            initial
        };

        let status = response.status();
        let text = read_body_text(response).await?;

        if status == StatusCode::UNAUTHORIZED {
            return Err(FritzError::AuthFailed(
                "The TR-064 username or password was rejected.".into(),
            ));
        }

        if status == StatusCode::INTERNAL_SERVER_ERROR {
            if let Some((code, desc)) = parse_soap_fault(&text) {
                return Err(FritzError::SoapFault {
                    code,
                    description: desc,
                });
            }
        }

        if !status.is_success() {
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: text.chars().take(240).collect(),
            });
        }

        Ok(text)
    }

    /// Performs an HTTP GET against a relative path or absolute URL returned by TR-064
    /// (e.g. `/hostlist.lua?sid=...` or `https://192.168.178.1:49443/calllist.lua?sid=...`).
    pub async fn get_tr064_path(&self, path_or_url: &str) -> Result<String> {
        let trimmed = path_or_url.trim();
        let (url, uri_for_digest) =
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                let parsed = url::Url::parse(trimmed)
                    .map_err(|e| FritzError::InvalidConfig(format!("Invalid URL: {e}")))?;
                let mut uri = parsed.path().to_string();
                if let Some(q) = parsed.query() {
                    uri.push('?');
                    uri.push_str(q);
                }
                (trimmed.to_string(), uri)
            } else {
                let normalized = if trimmed.starts_with('/') {
                    trimmed.to_string()
                } else {
                    format!("/{trimmed}")
                };
                (
                    format!("{}{}", self.config.tr064_base_url(), normalized),
                    normalized,
                )
            };

        let initial = self.http.get(&url).send().await?;
        let response = if initial.status() == StatusCode::UNAUTHORIZED {
            let www_auth = initial
                .headers()
                .get(WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FritzError::AuthFailed(
                        "401 Unauthorized without a WWW-Authenticate header.".into(),
                    )
                })?;

            let challenge = DigestChallenge::parse(www_auth)?;
            let cnonce = format!("{:016x}", simple_cnonce());
            let auth_header = challenge.authorization_header(
                &self.config.username,
                &self.config.password,
                "GET",
                &uri_for_digest,
                &cnonce,
                1,
            )?;

            self.http
                .get(&url)
                .header(AUTHORIZATION, auth_header)
                .send()
                .await?
        } else {
            initial
        };

        let status = response.status();
        let text = read_body_text(response).await?;
        if !status.is_success() {
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: text.chars().take(240).collect(),
            });
        }

        Ok(text)
    }

    /// Downloads binary bytes (such as TAM voice messages via `/download.lua?path=...`)
    /// from the TR-064 port (49000/49443), supporting both optional `sid` and HTTP Digest Auth.
    pub async fn get_tr064_bytes(&self, path_or_url: &str, sid: Option<&str>) -> Result<Vec<u8>> {
        let trimmed = path_or_url.trim();
        let base_url = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else {
            let normalized = if trimmed.starts_with('/') {
                trimmed.to_string()
            } else {
                format!("/{trimmed}")
            };
            format!("{}{}", self.config.tr064_base_url(), normalized)
        };

        let url = match sid {
            Some(s) if !s.is_empty() && !base_url.contains("sid=") => {
                if base_url.contains('?') {
                    format!("{base_url}&sid={s}")
                } else {
                    format!("{base_url}?sid={s}")
                }
            }
            _ => base_url,
        };

        let parsed = url::Url::parse(&url)
            .map_err(|e| FritzError::InvalidConfig(format!("Invalid URL: {e}")))?;
        let mut uri_for_digest = parsed.path().to_string();
        if let Some(q) = parsed.query() {
            uri_for_digest.push('?');
            uri_for_digest.push_str(q);
        }

        let initial = self.http.get(&url).send().await?;
        let response = if initial.status() == StatusCode::UNAUTHORIZED {
            let www_auth = initial
                .headers()
                .get(WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    FritzError::AuthFailed(
                        "401 Unauthorized without a WWW-Authenticate header.".into(),
                    )
                })?;

            let challenge = DigestChallenge::parse(www_auth)?;
            let cnonce = format!("{:016x}", simple_cnonce());
            let auth_header = challenge.authorization_header(
                &self.config.username,
                &self.config.password,
                "GET",
                &uri_for_digest,
                &cnonce,
                1,
            )?;

            self.http
                .get(&url)
                .header(AUTHORIZATION, auth_header)
                .send()
                .await?
        } else {
            initial
        };

        let status = response.status();
        if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
            return Err(FritzError::AuthFailed(
                "Access to the voicemail was denied (the SID may have expired or permission may be missing)."
                    .into(),
            ));
        }

        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        if !status.is_success() {
            let body = read_body_text(response).await.unwrap_or_default();
            return Err(FritzError::HttpStatus {
                status: status.as_u16(),
                body: body.chars().take(240).collect(),
            });
        }

        if content_type.contains("text/html") {
            return Err(FritzError::HttpStatus {
                status: 404,
                body: "FRITZ!Box returned HTML instead of audio data.".into(),
            });
        }

        Ok(read_body_bytes(response).await?)
    }
}

fn simple_cnonce() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x5a5a_c3c3_1234_5678)
}

fn parse_device_info(xml: &str) -> Result<DeviceInfo> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Invalid DeviceInfo XML: {e}")))?;

    let find_text = |tag: &str| -> Option<String> {
        doc.descendants()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    };

    let model_name = find_text("NewModelName").ok_or_else(|| {
        FritzError::Xml("NewModelName is missing from the TR-064 response.".into())
    })?;
    let software_version = find_text("NewSoftwareVersion").unwrap_or_else(|| "Unknown".into());
    let serial_number = find_text("NewSerialNumber");
    let uptime_seconds = find_text("NewUpTime").and_then(|v| v.parse::<u64>().ok());

    Ok(DeviceInfo {
        model_name,
        software_version,
        serial_number,
        uptime_seconds,
    })
}

fn parse_soap_fault(xml: &str) -> Option<(String, String)> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let code = doc
        .descendants()
        .find(|n| n.has_tag_name("errorCode"))
        .and_then(|n| n.text())
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let desc = doc
        .descendants()
        .find(|n| n.has_tag_name("errorDescription"))
        .and_then(|n| n.text())
        .unwrap_or("Unknown SOAP error")
        .trim()
        .to_string();
    Some((code, desc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_device_info_response() {
        let sample = r#"<?xml version="1.0"?>
        <s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
          <s:Body>
            <u:GetInfoResponse xmlns:u="urn:dslforum-org:service:DeviceInfo:1">
              <NewModelName>FRITZ!Box 7590 AX</NewModelName>
              <NewSoftwareVersion>259.07.81</NewSoftwareVersion>
              <NewSerialNumber>001122334455</NewSerialNumber>
              <NewUpTime>86400</NewUpTime>
            </u:GetInfoResponse>
          </s:Body>
        </s:Envelope>"#;

        let info = parse_device_info(sample).expect("parses device info");
        assert_eq!(info.model_name, "FRITZ!Box 7590 AX");
        assert_eq!(info.software_version, "259.07.81");
        assert_eq!(info.serial_number.as_deref(), Some("001122334455"));
        assert_eq!(info.uptime_seconds, Some(86400));
    }
}
