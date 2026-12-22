use serde::{Deserialize, Serialize};

use crate::error::{FritzError, Result};
use crate::tr064::Tr064Client;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WlanNetworkInfo {
    pub service_index: u8,
    pub label: String,
    pub is_guest: bool,
    pub enabled: bool,
    pub ssid: String,
    pub channel: Option<String>,
    pub passphrase: Option<String>,
    pub wifi_qr_payload: Option<String>,
}

impl Tr064Client {
    /// Fetches all configured WLAN interfaces (`WLANConfiguration:1..=3` or `4` on tri-band).
    /// On dual-band FRITZ!Box models: 1 = 2,4 GHz, 2 = 5 GHz, 3 = Gäste-WLAN.
    /// On single-band models: 1 = Haupt-WLAN, 2 = Gäste-WLAN.
    pub async fn get_wlan_networks(&self) -> Result<Vec<WlanNetworkInfo>> {
        let mut raw_list: Vec<(u8, String, Option<String>)> = Vec::new();

        for idx in 1u8..=4u8 {
            let control_path = format!("/upnp/control/wlanconfig{idx}");
            let service_type = format!("urn:dslforum-org:service:WLANConfiguration:{idx}");

            let Ok(info_xml) = self
                .soap_call(&control_path, &service_type, "GetInfo", "")
                .await
            else {
                continue;
            };

            let keys_xml = self
                .soap_call(&control_path, &service_type, "GetSecurityKeys", "")
                .await
                .ok();

            raw_list.push((idx, info_xml, keys_xml));
        }

        if raw_list.is_empty() {
            return Err(FritzError::Xml(
                "No Wi-Fi configuration was found on the FRITZ!Box.".into(),
            ));
        }

        let max_idx = raw_list.iter().map(|(i, _, _)| *i).max().unwrap_or(1);
        let mut networks = Vec::new();

        for (idx, info_xml, keys_xml) in raw_list {
            let is_guest = max_idx >= 2 && idx == max_idx;
            let label = if is_guest {
                "Guest Wi-Fi".to_string()
            } else if idx == 1 {
                "Wi-Fi (2.4 GHz)".to_string()
            } else if idx == 2 {
                "Wi-Fi (5 GHz)".to_string()
            } else {
                format!("Wi-Fi ({idx})")
            };

            if let Ok(net) =
                parse_wlan_network(idx, label, is_guest, &info_xml, keys_xml.as_deref())
            {
                networks.push(net);
            }
        }

        Ok(networks)
    }

    /// Enables or disables a WLAN interface (`WLANConfiguration:{service_index}`).
    pub async fn set_wlan_enabled(&self, service_index: u8, enabled: bool) -> Result<()> {
        if !(1..=4).contains(&service_index) {
            return Err(FritzError::InvalidConfig(
                "Invalid WLAN service index.".into(),
            ));
        }
        let control_path = format!("/upnp/control/wlanconfig{service_index}");
        let service_type = format!("urn:dslforum-org:service:WLANConfiguration:{service_index}");
        let flag = if enabled { 1 } else { 0 };
        let args = format!("<NewEnable>{flag}</NewEnable>");

        self.soap_call(&control_path, &service_type, "SetEnable", &args)
            .await?;
        Ok(())
    }
}

fn find_tag(xml: &str, tag: &str) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    doc.descendants()
        .find(|n| n.has_tag_name(tag))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
}

fn escape_wifi_qr(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace(':', "\\:")
        .replace('"', "\\\"")
}

pub fn build_wifi_qr_payload(ssid: &str, passphrase: Option<&str>) -> String {
    let s = escape_wifi_qr(ssid);
    match passphrase.filter(|p| !p.is_empty()) {
        Some(pw) => format!("WIFI:T:WPA;S:{s};P:{};;", escape_wifi_qr(pw)),
        None => format!("WIFI:T:nopass;S:{s};;"),
    }
}

fn parse_wlan_network(
    service_index: u8,
    label: String,
    is_guest: bool,
    info_xml: &str,
    keys_xml: Option<&str>,
) -> Result<WlanNetworkInfo> {
    let enabled = find_tag(info_xml, "NewEnable")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let ssid = find_tag(info_xml, "NewSSID")
        .ok_or_else(|| FritzError::Xml("NewSSID is missing from the WLAN response.".into()))?;
    let channel = find_tag(info_xml, "NewChannel").filter(|c| c != "0");

    let passphrase = keys_xml.and_then(|xml| {
        find_tag(xml, "NewKeyPassphrase").or_else(|| find_tag(xml, "NewPreSharedKey"))
    });

    let wifi_qr_payload = Some(build_wifi_qr_payload(&ssid, passphrase.as_deref()));

    Ok(WlanNetworkInfo {
        service_index,
        label,
        is_guest,
        enabled,
        ssid,
        channel,
        passphrase,
        wifi_qr_payload,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wlan_and_builds_qr_payload() {
        let info_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
          <s:Body><u:GetInfoResponse xmlns:u="urn:dslforum-org:service:WLANConfiguration:3">
            <NewEnable>1</NewEnable>
            <NewSSID>FRITZ!Box Gastzugang</NewSSID>
            <NewChannel>6</NewChannel>
          </u:GetInfoResponse></s:Body></s:Envelope>"#;
        let keys_xml = r#"<s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/">
          <s:Body><u:GetSecurityKeysResponse xmlns:u="urn:dslforum-org:service:WLANConfiguration:3">
            <NewKeyPassphrase>geheim;123</NewKeyPassphrase>
          </u:GetSecurityKeysResponse></s:Body></s:Envelope>"#;

        let info = parse_wlan_network(3, "Guest Wi-Fi".into(), true, info_xml, Some(keys_xml))
            .expect("parses wlan");
        assert!(info.enabled);
        assert!(info.is_guest);
        assert_eq!(info.ssid, "FRITZ!Box Gastzugang");
        assert_eq!(info.channel.as_deref(), Some("6"));
        assert_eq!(info.passphrase.as_deref(), Some("geheim;123"));
        assert_eq!(
            info.wifi_qr_payload.as_deref(),
            Some(r#"WIFI:T:WPA;S:FRITZ!Box Gastzugang;P:geheim\;123;;"#)
        );
    }
}
