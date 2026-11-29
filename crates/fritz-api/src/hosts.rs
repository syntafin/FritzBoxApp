use serde::{Deserialize, Serialize};

use crate::error::{FritzError, Result};
use crate::tr064::Tr064Client;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkHost {
    pub name: String,
    pub ip_address: String,
    pub mac_address: String,
    pub active: bool,
    pub interface_type: String,
    pub speed_mbps: Option<u32>,
    pub is_guest: bool,
}

impl Tr064Client {
    /// Fetches all known home-network devices in one request via `Hosts:1#X_AVM-DE_GetHostListPath`.
    pub async fn get_network_hosts(&self) -> Result<Vec<NetworkHost>> {
        let path_xml = self
            .soap_call(
                "/upnp/control/hosts",
                "urn:dslforum-org:service:Hosts:1",
                "X_AVM-DE_GetHostListPath",
                "",
            )
            .await?;

        let list_path = parse_host_list_path(&path_xml)?;
        let list_xml = self.get_tr064_path(&list_path).await?;
        let mut hosts = parse_host_list_xml(&list_xml)?;

        hosts.sort_by(|a, b| {
            b.active
                .cmp(&a.active)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        Ok(hosts)
    }

    /// Sends a Wake-on-LAN magic packet from the FRITZ!Box to the given MAC address.
    pub async fn wake_on_lan(&self, mac_address: &str) -> Result<()> {
        let mac = mac_address.trim();
        if mac.is_empty() {
            return Err(FritzError::InvalidConfig(
                "MAC-Adresse darf nicht leer sein.".into(),
            ));
        }

        let args = format!("<NewMACAddress>{mac}</NewMACAddress>");
        self.soap_call(
            "/upnp/control/hosts",
            "urn:dslforum-org:service:Hosts:1",
            "X_AVM-DE_WakeOnLANByMACAddress",
            &args,
        )
        .await?;

        Ok(())
    }
}

fn parse_host_list_path(xml: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("HostListPath-XML ungültig: {e}")))?;

    doc.descendants()
        .find(|n| n.has_tag_name("NewX_AVM-DE_HostListPath"))
        .and_then(|n| n.text())
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            FritzError::Xml("Feld NewX_AVM-DE_HostListPath fehlt in der Antwort.".into())
        })
}

fn parse_host_list_xml(xml: &str) -> Result<Vec<NetworkHost>> {
    let doc = roxmltree::Document::parse(xml)
        .map_err(|e| FritzError::Xml(format!("Host-Liste-XML ungültig: {e}")))?;

    let mut hosts = Vec::new();
    for item in doc.descendants().filter(|n| n.has_tag_name("Item")) {
        let child_text = |tag: &str| -> String {
            item.children()
                .find(|c| c.has_tag_name(tag))
                .and_then(|c| c.text())
                .unwrap_or("")
                .trim()
                .to_string()
        };

        let name = child_text("HostName");
        let ip_address = child_text("IPAddress");
        let mac_address = child_text("MACAddress");
        let active = child_text("Active") == "1";
        let interface_type = child_text("InterfaceType");
        let speed_mbps = child_text("X_AVM-DE_Speed")
            .parse::<u32>()
            .ok()
            .filter(|&v| v > 0);
        let is_guest = child_text("X_AVM-DE_Guest") == "1";

        hosts.push(NetworkHost {
            name: if name.is_empty() {
                ip_address.clone()
            } else {
                name
            },
            ip_address,
            mac_address,
            active,
            interface_type: if interface_type.is_empty() {
                "Unbekannt".into()
            } else {
                interface_type
            },
            speed_mbps,
            is_guest,
        });
    }

    Ok(hosts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_host_list_xml() {
        let sample = r#"<?xml version="1.0" encoding="utf-8"?>
        <List>
          <Item>
            <Index>1</Index>
            <IPAddress>192.168.178.20</IPAddress>
            <MACAddress>AA:BB:CC:DD:EE:FF</MACAddress>
            <Active>1</Active>
            <HostName>Workstation</HostName>
            <InterfaceType>Ethernet</InterfaceType>
            <X_AVM-DE_Speed>1000</X_AVM-DE_Speed>
            <X_AVM-DE_Guest>0</X_AVM-DE_Guest>
          </Item>
          <Item>
            <Index>2</Index>
            <IPAddress>192.168.178.42</IPAddress>
            <MACAddress>11:22:33:44:55:66</MACAddress>
            <Active>0</Active>
            <HostName>Handy</HostName>
            <InterfaceType>802.11</InterfaceType>
            <X_AVM-DE_Speed>0</X_AVM-DE_Speed>
            <X_AVM-DE_Guest>1</X_AVM-DE_Guest>
          </Item>
        </List>"#;

        let hosts = parse_host_list_xml(sample).expect("parses hosts");
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].name, "Workstation");
        assert!(hosts[0].active);
        assert_eq!(hosts[0].speed_mbps, Some(1000));
        assert!(!hosts[1].active);
        assert!(hosts[1].is_guest);
    }
}
