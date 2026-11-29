use serde::{Deserialize, Serialize};

use crate::error::{FritzError, Result};
use crate::tr064::Tr064Client;
use crate::DeviceInfo;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub upgrade_available: bool,
    pub available_version: Option<String>,
    pub info_url: Option<String>,
    pub update_state: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatus {
    pub device_info: DeviceInfo,
    pub update_info: UpdateInfo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLogEntry {
    pub timestamp: String,
    pub message: String,
}

impl Tr064Client {
    /// Checks `DeviceInfo:1#GetInfo` and `UserInterface:1#GetInfo` for FRITZ!OS update status.
    pub async fn get_system_status(&self) -> Result<SystemStatus> {
        let device_fut = self.get_device_info();
        let update_fut = self.get_update_info();
        let (device_info, update_info) = tokio::try_join!(device_fut, update_fut)?;

        Ok(SystemStatus {
            device_info,
            update_info,
        })
    }

    pub async fn get_update_info(&self) -> Result<UpdateInfo> {
        let xml = self
            .soap_call(
                "/upnp/control/userif",
                "urn:dslforum-org:service:UserInterface:1",
                "GetInfo",
                "",
            )
            .await?;

        parse_update_info(&xml)
    }

    /// Fetches the FRITZ!Box event log via `DeviceInfo:1#GetDeviceLog`.
    pub async fn get_device_log(&self) -> Result<Vec<DeviceLogEntry>> {
        let xml = self
            .soap_call(
                "/upnp/control/deviceinfo",
                "urn:dslforum-org:service:DeviceInfo:1",
                "GetDeviceLog",
                "",
            )
            .await?;

        parse_device_log(&xml)
    }
}

fn parse_update_info(xml: &str) -> Result<UpdateInfo> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("UserInterface-XML ungültig: {e}")))?;

    let find = |tag: &str| -> Option<String> {
        doc.descendants()
            .find(|n| n.has_tag_name(tag))
            .and_then(|n| n.text())
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
    };

    let upgrade_available = find("NewUpgradeAvailable")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let available_version = find("NewX_AVM-DE_Version");
    let info_url = find("NewX_AVM-DE_InfoURL");
    let update_state = find("NewX_AVM-DE_UpdateState");

    Ok(UpdateInfo {
        upgrade_available,
        available_version,
        info_url,
        update_state,
    })
}

fn parse_device_log(xml: &str) -> Result<Vec<DeviceLogEntry>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("DeviceLog-XML ungültig: {e}")))?;

    let raw = doc
        .descendants()
        .find(|n| n.has_tag_name("NewDeviceLog"))
        .and_then(|n| n.text())
        .unwrap_or("");

    let mut entries = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        // Standard FRITZ!Box log line starts with "DD.MM.YY HH:MM:SS <message>"
        let parts: Vec<&str> = trimmed.splitn(3, ' ').collect();
        if parts.len() == 3 && parts[0].contains('.') && parts[1].contains(':') {
            entries.push(DeviceLogEntry {
                timestamp: format!("{} {}", parts[0], parts[1]),
                message: parts[2].trim().to_string(),
            });
        } else {
            entries.push(DeviceLogEntry {
                timestamp: String::new(),
                message: trimmed.to_string(),
            });
        }
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_update_info_response() {
        let sample = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:GetInfoResponse xmlns:u="urn:dslforum-org:service:UserInterface:1">
                <NewUpgradeAvailable>1</NewUpgradeAvailable>
                <NewX_AVM-DE_Version>08.02</NewX_AVM-DE_Version>
                <NewX_AVM-DE_InfoURL>https://download.avm.de/info.txt</NewX_AVM-DE_InfoURL>
                <NewX_AVM-DE_UpdateState>UpdateAvailable</NewX_AVM-DE_UpdateState>
            </u:GetInfoResponse></s:Body></s:Envelope>"#;

        let info = parse_update_info(sample).expect("parses update info");
        assert!(info.upgrade_available);
        assert_eq!(info.available_version.as_deref(), Some("08.02"));
        assert_eq!(info.update_state.as_deref(), Some("UpdateAvailable"));
    }

    #[test]
    fn parses_device_log_lines() {
        let sample = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
            <s:Body><u:GetDeviceLogResponse xmlns:u="urn:dslforum-org:service:DeviceInfo:1">
                <NewDeviceLog>29.11.26 14:22:05 Internetverbindung wurde erfolgreich hergestellt.
29.11.26 14:21:58 DSL ist verfügbar.</NewDeviceLog>
            </u:GetDeviceLogResponse></s:Body></s:Envelope>"#;

        let entries = parse_device_log(sample).expect("parses log");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].timestamp, "29.11.26 14:22:05");
        assert_eq!(
            entries[0].message,
            "Internetverbindung wurde erfolgreich hergestellt."
        );
    }
}
